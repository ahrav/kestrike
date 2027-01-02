use std::cell::{Cell, RefCell};
use std::collections::btree_map::Entry;
use std::num::NonZeroU64;
use std::rc::Rc;
use std::sync::atomic::Ordering;

use super::capture::{Behind, Pass, Unit, nanos};
use super::capture_tests::{
    CaptureDuties, Unanswered, capture_duties_under, change_behind, cut_covers_the_log,
    owe_each_slot, policy_bounded, policy_every, published, replaced, shard_record, slot_pass,
};
use super::tests::{Filling, records};
use super::view_tests::{Events, Listing};
use super::{Duties, Open};
use crate::failover::records::{Ancestry, NamedCheckpoint, Record, ShardRecord, Suffix};
use crate::failover::serving::{Cause, Event, State};
use crate::host::duties::tests::TEST_VIEW_US as VIEW_US;
use crate::host::lane::tests::bounds;
use crate::host::lane::{Lane, Plane};
use crate::host::serve::loop_tests::{
    ROUND_US, Rounds, Stage, TestOwner, staged_fresh, staged_over,
};
use crate::host::serve::tests::content;
use crate::host::serve::tests::warm_volume_certified;
use crate::host::{Exit, HostGate, Rerun};
use crate::net::{Outcome as Fetched, RequestId, SessionState};
use crate::storage::checkpoint::{
    Checkpoint, LostTries, PlacementRefusal, PossiblyNamed, ReserveRefusal, SUBMITTED,
    StageRefusal, StagedCheckpoint, SuffixBounds, SuffixDue, UNIT_LEN, UnitTerms, WriteRefused,
};
use crate::storage::device::sim::Media;
use crate::storage::owner_fixture::{reserve_at, set_clock, try_reserve_at};
use crate::storage::page_coverage::Interval;
use crate::storage::store::sim::Arm;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store::{
    Client, Item, Key, Outcome, Store, StoreError, Unavailable, Version, Write,
};
use crate::storage::store_tests::shard;
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_sim::{
    PlanReserve, checkpoint_entries, layout, object_key, plan_reserve, region,
};
use crate::storage::{
    CacheVersion, CapturePolicy, EngineBudget, FillPublishError, InvalidateError, Storage,
    SuffixRefusal, SuffixShort, WorkBudget,
};

#[path = "duties_power_cut_tests.rs"]
pub(crate) mod power_cut_tests;

#[path = "duties_step_need_sample_tests.rs"]
mod need_sample_tests;

#[path = "duties_step_lost_try_tests.rs"]
mod lost_try_tests;

#[path = "duties_slot_return_tests.rs"]
mod slot_return_tests;

#[path = "duties_reuse_tests.rs"]
mod reuse_tests;

#[path = "duties_page_step_tests.rs"]
mod page_step_tests;

#[path = "duties_ask_tests.rs"]
mod ask_tests;

#[path = "duties_lane_round_tests.rs"]
mod lane_round_tests;

/// `NEVER` puts the time ceiling beyond the test duration, so only a due publication starts a capture pass.
pub(crate) const NEVER: u64 = 1 << 60;

/// The fixture's step period, half the view period.
pub(super) const STEP_US: u64 = VIEW_US / 2;

/// Feeds and publishes one FILL of object `n` with `payload`. `None` while the fill is pending, and `None` with
/// `filling` left empty when the storage refused the fill's begin or its reservation.
pub(crate) fn fill<'w>(
    owner: &mut TestOwner<'w>,
    storage: &'w Storage<TestPlatform>,
    filling: &mut Filling<'w>,
    (n, payload): (u8, &[u8]),
) -> Option<Result<(), FillPublishError>> {
    if filling.is_none() {
        let fill = try_reserve_at(storage, &object_key(n), 4, 40)?;
        *filling = Some((fill, 0));
    }
    let (fill, taken) = filling.as_mut()?;
    if !owner.fill_progress(fill).is_ready() {
        let mut budget = WorkBudget::with_io(0, usize::MAX, usize::MAX);
        if *taken < payload.len()
            && let Ok(more) = owner.receive_fill(fill, &payload[*taken..], &mut budget)
        {
            *taken += more;
        }
        return None;
    }
    let (fill, _) = filling.take()?;
    let mut budget = WorkBudget::new(1024);
    Some(owner.publish_fill(fill, u64::MAX, 2, &mut budget).map(drop))
}

/// Sets `storage`'s clock to the turn time `now` and services the fill tables of both index shards. The fixture's
/// owner runs no fill service, so a tenure that fills returns departed fill records to Free itself.
pub(super) fn tick_fills(storage: &Storage<TestPlatform>, now: u64) {
    set_clock(storage, &[Some(nanos(now))]);
    for shard in 0..2 {
        let mut budget = WorkBudget::new(1 << 12);
        let _ = storage.service_fills(crate::index::ShardIndex(shard), 2, &mut budget);
    }
}

/// The durable end of `storage`'s suffix log once the log is idle with its head at that end: `None` while a block is
/// open or awaits durability, and where the sample of the log is refused.
pub(super) fn settled_end(storage: &Storage<TestPlatform>) -> Option<u64> {
    match storage.with_suffix(|log| (log.idle(), log.head(), log.durable())) {
        Ok((true, head, durable)) if head == durable => Some(durable),
        _ => None,
    }
}

/// `Churn` appends a FILL and an INVALIDATE to the suffix for each key before advancing to the next key. A FILL
/// whose publish the storage refuses moves to the next key too; `published` counts the FILLs that published,
/// `refused` holds the refusals of the others and `refusing` counts the run of them since the last FILL that
/// published. A refused begin or reservation moves to the next key uncounted.
pub(super) struct Churn<'w> {
    key: u8,
    filling: Filling<'w>,
    pub(super) published: u32,
    pub(super) refused: Vec<FillPublishError>,
    pub(super) refusing: u32,
    pub(super) unreserved: u32,
    /// The key of the last FILL whose publish the storage refused.
    pub(super) refused_key: Option<u8>,
}

impl<'w> Churn<'w> {
    pub(super) fn new() -> Self {
        Self {
            key: 11,
            filling: None,
            published: 0,
            refused: Vec::new(),
            refusing: 0,
            unreserved: 0,
            refused_key: None,
        }
    }

    fn next(&mut self) {
        self.key = if self.key == 60 { 11 } else { self.key + 1 };
    }

    /// Runs one step at turn time `now`, whose nanoseconds the storage's clock reads, so the suffix's open block
    /// seals once its flush interval passed.
    pub(super) fn step(
        &mut self,
        owner: &mut TestOwner<'w>,
        storage: &'w Storage<TestPlatform>,
        now: u64,
    ) {
        tick_fills(storage, now);
        match fill(
            owner,
            storage,
            &mut self.filling,
            (self.key, &content(self.key, self.key)),
        ) {
            None if self.filling.is_none() => {
                self.unreserved += 1;
                self.next();
            }
            None => {}
            Some(Ok(())) => {
                let mut budget = WorkBudget::new(1 << 20);
                let removed = owner.invalidate(&object_key(self.key), 4, &mut budget);
                assert!(removed.is_ok(), "{removed:?}");
                self.published += 1;
                self.refusing = 0;
                self.next();
            }
            Some(Err(refused)) => {
                self.refused.push(refused);
                self.refused_key = Some(self.key);
                self.refusing += 1;
                self.next();
            }
        }
    }
}

/// When the head lies within 5 blocks of the reserved end, a step records the lesser of the capacity and the
/// position 8 blocks past the head as the new reserved end.
pub(super) fn wide() -> SuffixBounds {
    SuffixBounds {
        step: 8,
        margin: 5,
        ..bounds()
    }
}

pub(super) fn plan_reserve_in_small() -> PlanReserve {
    let removals = wide().limits.uncertified;
    assert_eq!(
        removals, 16,
        "the plan's reserve in small: one unit for each block the suffix log admits above its certified end"
    );
    plan_reserve(removals)
}

fn step_duties_every<'w>(
    stage: &Stage<'w>,
    policy: Option<CapturePolicy>,
    step_us: u64,
) -> CaptureDuties<'w> {
    step_duties_on(stage, stage.store.clone(), policy, step_us)
}

/// [`step_duties`] whose lane reaches the stage's store through `store`, with a step period of `step_us`.
pub(super) fn step_duties_on<'w, S: crate::storage::store::Store, D: crate::storage::Disk>(
    stage: &Stage<'w, D>,
    store: S,
    policy: Option<CapturePolicy>,
    step_us: u64,
) -> Duties<'w, S, MemLog, TestPlatform> {
    let client = Client::open(store, MemLog::default()).unwrap();
    step_duties_over(stage, client, policy, step_us)
}

pub(super) fn step_duties_over<'w, S: crate::storage::store::Store, D: crate::storage::Disk>(
    stage: &Stage<'w, D>,
    client: Client<S, MemLog>,
    policy: Option<CapturePolicy>,
    step_us: u64,
) -> Duties<'w, S, MemLog, TestPlatform> {
    let duties = Duties::new(
        (
            &HostGate::qualified(),
            crate::failover::reconcile::StandbyGate::qualified(),
        ),
        Lane::inline(client, stage.storage),
        records(),
        None,
        wide(),
        super::tests::periods().with_step(NonZeroU64::new(step_us).unwrap()),
    );
    let mut duties = duties;
    duties.margin_only = true;
    match policy {
        Some(policy) => duties.capturing(policy, EngineBudget::unlimited()).unwrap(),
        None => duties,
    }
}

pub(super) fn step_duties<'w>(
    stage: &Stage<'w>,
    policy: Option<CapturePolicy>,
) -> CaptureDuties<'w> {
    step_duties_every(stage, policy, STEP_US)
}

/// [`step_duties`] of `host`'s owner process.
pub(super) fn step_duties_for<'w>(
    stage: &Stage<'w>,
    policy: Option<CapturePolicy>,
    host: crate::failover::records::Host,
) -> CaptureDuties<'w> {
    let mut duties = step_duties(stage, policy);
    duties.records = super::tests::records_for(host);
    duties
}

/// The capture counter and slot of the pass's stage while it writes or proves.
fn pass_stage(duties: &CaptureDuties<'_>) -> Option<(u32, u32)> {
    match &duties.capture.as_ref()?.pass {
        Pass::Writing {
            counter, staged, ..
        }
        | Pass::Proving { counter, staged } => Some((*counter, staged.slot())),
        _ => None,
    }
}

pub(super) fn idle(duties: &CaptureDuties<'_>) -> bool {
    matches!(duties.capture.as_ref().unwrap().pass, Pass::Idle)
}

#[derive(Default)]
struct Gets {
    pending: Option<(RequestId, Vec<u8>)>,
    served: u64,
}

impl Gets {
    fn step(&mut self, rounds: &Rounds<'_>, from: bool) {
        let active = rounds.client.borrow().state() == SessionState::Active;
        if from && active && self.pending.is_none() {
            self.pending = Some((rounds.get(1), Vec::new()));
        }
        if let Some((id, bytes)) = self.pending.as_mut()
            && let Some(outcome) = rounds.fetched(*id, bytes)
        {
            assert_eq!(outcome, Fetched::Complete);
            self.served += 1;
            self.pending = None;
        }
    }
}

#[test]
fn a_step_each_period_and_sooner_by_need_records_the_ends_in_the_store_before_the_log_admits_past_them()
 {
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = step_duties(&stage, None);
        let storage = stage.storage;
        let store = stage.store.clone();
        let mut churn = Churn::new();
        let mut submitted = Vec::new();
        let mut behind_view = 0_u64;
        let ended = Cell::new(false);
        let SuffixBounds {
            step,
            margin,
            limits,
        } = wide();
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let at = duties.step_at;
                let held = duties.suffix_due().unwrap_or_default();
                let needed = storage
                    .with_suffix(|log| {
                        log.extension(step, margin).is_some()
                            || log.certification_due(margin)
                            || (!held.handoff && log.handoff_due(margin))
                            || (!held.publication && log.publication_due(margin))
                    })
                    .unwrap();
                let exit = duties.turn(owner, now);
                if duties.open != Open::Opened {
                    return exit;
                }
                if duties.step_at != at {
                    submitted.push((now, now >= at, needed, std::mem::take(&mut behind_view)));
                } else if now >= at {
                    assert!(
                        duties.viewing.is_some() && behind_view == 0,
                        "a due step waits one turn, behind a view: {submitted:?}"
                    );
                    behind_view += 1;
                }
                churn.step(owner, storage, now);
                let session = owner.tenure().get();
                let recorded = *shard_record(&store)
                    .ancestry
                    .as_slice()
                    .iter()
                    .rfind(|suffix| suffix.session == session)
                    .expect("the tenure recorded its suffix");
                let (log, head) = storage
                    .with_suffix(|log| (log.recorded(), log.head()))
                    .unwrap();
                assert!(log.end <= recorded.end, "{log:?} past {recorded:?}");
                assert!(
                    log.certified <= recorded.certified,
                    "{log:?} past {recorded:?}"
                );
                assert!(
                    head <= log.certified + limits.uncertified,
                    "the head {head} past the uncertified limit of {log:?}"
                );
                ended.set(recorded.certified > recorded.start + 8 && submitted.len() >= 16);
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert!(
            (churn.refused.iter())
                .all(|refused| *refused == FillPublishError::History(SuffixShort::Room)),
            "{:?}",
            churn.refused
        );
        let realized = STEP_US.next_multiple_of(ROUND_US);
        let (mut at_period, mut sooner) = (0, 0);
        for pair in submitted.windows(2) {
            let ((last, ..), (next, due, needed, behind_view)) = (pair[0], pair[1]);
            match due {
                true => {
                    assert_eq!(
                        next - last,
                        realized + behind_view * ROUND_US,
                        "a step one step period behind the last: {submitted:?}"
                    );
                    at_period += 1;
                }
                false => {
                    assert!(
                        needed,
                        "a step ahead of its period with no need: {submitted:?}"
                    );
                    sooner += 1;
                }
            }
        }
        assert!(at_period >= 1 && sooner >= 1, "{submitted:?}");
    });
}

fn churned_within_one_period(rounds: u64, period_only: bool) -> (u32, Vec<FillPublishError>) {
    let _reserve = plan_reserve_in_small();
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = step_duties_every(&stage, None, 1 << 40);
        duties.period_only = period_only;
        let storage = stage.storage;
        let store = stage.store.clone();
        let mut churn = Churn::new();
        let opened = Cell::new(None::<u64>);
        let ended = Cell::new(false);
        let uncertified = wide().limits.uncertified;
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                if duties.open != Open::Opened {
                    return exit;
                }
                let from = opened.get().unwrap_or(now);
                opened.set(Some(from));
                churn.step(owner, storage, now);
                let session = owner.tenure().get();
                let recorded = *shard_record(&store)
                    .ancestry
                    .as_slice()
                    .iter()
                    .rfind(|suffix| suffix.session == session)
                    .expect("the tenure recorded its suffix");
                let (log, head) = storage
                    .with_suffix(|log| (log.recorded(), log.head()))
                    .unwrap();
                assert!(
                    log.end <= recorded.end && log.certified <= recorded.certified,
                    "{log:?} past {recorded:?}"
                );
                assert!(
                    head <= log.certified + uncertified,
                    "the head {head} past the uncertified limit of {log:?}"
                );
                ended.set(now >= from + rounds * ROUND_US);
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        (churn.published, churn.refused)
    })
}

#[test]
fn a_step_goes_out_ahead_of_its_period_once_the_head_stands_within_the_margin_of_an_end() {
    let (published, refused) = churned_within_one_period(2_000, false);
    assert!(
        u64::from(published) >= 2 * wide().step,
        "{published} published, {refused:?}"
    );
}

#[test]
fn duties_that_step_at_the_period_alone_stop_at_their_first_reservation() {
    let (published, refused) = churned_within_one_period(2_000, true);
    assert!(u64::from(published) <= wide().step, "{published} published");
    assert!(!refused.is_empty(), "the log refused no FILL");
    assert!(
        (refused.iter()).all(|refused| *refused == FillPublishError::History(SuffixShort::Room)),
        "{refused:?}"
    );
}

#[test]
fn a_step_due_by_need_goes_out_ahead_of_a_proved_pass_s_publish() {
    a_needed_step_goes_ahead_of_a_proved_pass(false);
}

#[test]
fn a_needed_step_whose_period_has_passed_goes_out_ahead_of_a_proved_pass_s_publish() {
    a_needed_step_goes_ahead_of_a_proved_pass(true);
}

fn a_needed_step_goes_ahead_of_a_proved_pass(overdue: bool) {
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = step_duties_every(&stage, Some(policy_every(1_000_000)), 1 << 40);
        let storage = stage.storage;
        let mut churn = Churn::new();
        let SuffixBounds { step, margin, .. } = wide();
        let (mut held, mut released, mut ahead, mut turns) = (false, false, 0_u32, 0_u32);
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let at = duties.step_at;
                let running = matches!(
                    duties.capture.as_ref().unwrap().pass,
                    Pass::Walking { .. }
                        | Pass::Walked { .. }
                        | Pass::Encoding { .. }
                        | Pass::Writing { .. }
                );
                let view_due = now >= duties.view_at && duties.viewing.is_none();
                if !held && running && duties.lane.outstanding() == 0 && view_due {
                    duties.lane.inline_mut().hold();
                    held = true;
                }
                if duties.capture_due(now) == Some(true) {
                    duties.owe_publication();
                }
                let exit = duties.turn(owner, now);
                turns += 1;
                let pass = &duties.capture.as_ref().unwrap().pass;
                let (proving, publishing) = (
                    matches!(pass, Pass::Proving { .. }),
                    matches!(pass, Pass::Publishing { .. }),
                );
                let stepped = duties.step_at != at;
                if released && ahead == 0 && (stepped || publishing) {
                    assert!(
                        stepped && proving,
                        "the Publish went out ahead of the step due by need"
                    );
                    ahead += 1;
                }
                if duties.open == Open::Opened && published(&duties) >= 1 && !released {
                    churn.step(owner, storage, now);
                }
                let needed = storage
                    .with_suffix(|log| {
                        log.extension(step, margin).is_some() || log.certification_due(margin)
                    })
                    .unwrap();
                if held && !released && proving && needed {
                    assert!(duties.viewing.is_some(), "a held view keeps the lane");
                    if overdue {
                        duties.step_at = now;
                    }
                    duties.lane.inline_mut().release_all();
                    released = true;
                }
                ended.set((ahead >= 1 && published(&duties) >= 2) || turns > 12_000);
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert!(
            ahead >= 1,
            "no proved pass met a step due by need: held {held}, released {released}, {} published, pass {:?}, \
             viewing {}, outstanding {}, refused {}",
            published(&duties),
            std::mem::discriminant(&duties.capture.as_ref().unwrap().pass),
            duties.viewing.is_some(),
            duties.lane.outstanding(),
            churn.refused.len()
        );
        assert!(
            published(&duties) >= 2,
            "the pass published behind the step"
        );
    });
}

#[test]
fn a_step_by_need_whose_sample_lost_the_capture_mutex_goes_again_one_turn_behind_its_adoption() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = step_duties_every(&stage, None, 1 << 40);
        duties.lane.inline_mut().defer();
        let storage = stage.storage;
        let mut churn = Churn::new();
        let (mut lost_at, mut again_at, mut turn) = (None::<u32>, None::<u32>, 0_u32);
        let mut lost = 0;
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                turn += 1;
                let (early, at) = (now < duties.step_at, duties.step_at);
                let exit = duties.turn(owner, now);
                lost = owner.report().lane_lost.sample;
                let stepped = duties.step_at != at;
                match (lost_at, stepped && early) {
                    (None, true) => {
                        let ran = storage
                            .with_suffix(|_| duties.lane.inline_mut().release_deferred())
                            .expect("the capture mutex");
                        assert!(ran, "the step by need ran under the held mutex");
                        lost_at = Some(turn);
                    }
                    (Some(_), true) if again_at.is_none() => again_at = Some(turn),
                    _ => {}
                }
                while duties.lane.inline_mut().release_deferred() {}
                if duties.open == Open::Opened {
                    churn.step(owner, storage, now);
                }
                let reserved = storage.with_suffix(|log| log.reserved()).unwrap();
                let extended = again_at.is_some() && reserved > wide().step;
                exit.or((extended || turn > 4_000).then_some(Exit::Stopped))
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let lost_at = lost_at.expect("a step went out by need");
        assert_eq!(
            again_at,
            Some(lost_at + 2),
            "the step behind the lost sample went out one turn behind the turn that adopted it"
        );
        assert_eq!(lost, 1, "the report counts the one lost sample");
    });
}

#[test]
fn a_pass_under_way_has_the_set_on_the_turn_that_adopts_a_step_by_need() {
    let _reserve = plan_reserve_in_small();
    let (mut met, mut kept, mut behind) = (0_u32, 0_u32, 0_u32);
    for flight in 4_u32..=10 {
        staged_over(warm_volume_certified(0), |mut stage| {
            stage.patience = 1_000 * ROUND_US;
            let mut duties = step_duties_every(&stage, Some(policy_every(1_000_000)), 1 << 40);
            duties.lane.inline_mut().hold();
            let storage = stage.storage;
            let mut churn = Churn::new();
            let SuffixBounds { step, margin, .. } = wide();
            let (mut out, mut turn) = (None::<u32>, 0_u32);
            let mut owed = false;
            let (served, _) = stage.serve_until(
                |_, _, _| {},
                |owner, now| {
                    turn += 1;
                    let landed = out.is_some_and(|at| turn >= at + flight)
                        && duties.lane.inline_mut().release();
                    if landed {
                        out = None;
                    }
                    let under_way = !matches!(
                        duties.capture.as_ref().unwrap().pass,
                        Pass::Idle | Pass::Publishing { .. } | Pass::Finishing { .. }
                    );
                    let needed = storage
                        .with_suffix(|log| {
                            log.extension(step, margin).is_some() || log.certification_due(margin)
                        })
                        .unwrap();
                    let adopts = landed && duties.stepping && under_way && needed;
                    let (early, at) = (now < duties.step_at, duties.step_at);
                    let exit = duties.turn(owner, now);
                    let stepped = early && duties.stepping && duties.step_at != at;
                    behind += u32::from(owed && stepped);
                    owed = adopts && !stepped;
                    met += u32::from(adopts);
                    kept += u32::from(adopts && stepped);
                    if out.is_none() && duties.lane.inline_mut().held() > 0 {
                        out = Some(turn);
                    }
                    if duties.open == Open::Opened {
                        churn.step(owner, storage, now);
                    }
                    exit.or((turn > 400).then_some(Exit::Stopped))
                },
            );
            let whole = storage.with_suffix(|log| log.idle()) == Ok(true);
            assert!(
                match &served.exit {
                    Exit::Stopped => whole,
                    Exit::Fault(fault) =>
                        !whole && fault.starts_with(crate::host::serve::TAIL_LEFT),
                    _ => false,
                },
                "the stage's platform clock stands still, so a block whose try is put off never goes out: {flight}: {:?}",
                served.exit
            );
        });
    }
    assert!(
        met >= 1,
        "no turn adopted a step beside a pass under way and a need"
    );
    assert!(
        kept == 0 && behind >= 1,
        "of {met} such turns, {kept} sent the next step by need and {behind} left it to the next turn"
    );
}

#[test]
fn a_need_whose_sample_found_the_capture_mutex_busy_sends_its_step_on_the_next_turn() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = step_duties_every(&stage, None, 1 << 40);
        let storage = stage.storage;
        let mut churn = Churn::new();
        let SuffixBounds { step, margin, .. } = wide();
        let (mut busy_at, mut stepped_at, mut turn) = (None::<u32>, None::<u32>, 0_u32);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                turn += 1;
                let (early, at) = (now < duties.step_at, duties.step_at);
                let needed = storage
                    .with_suffix(|log| {
                        log.extension(step, margin).is_some() || log.certification_due(margin)
                    })
                    .unwrap();
                let due =
                    duties.open == Open::Opened && early && needed && duties.suffix_moved(now);
                let exit = match busy_at.is_none() && due {
                    true => {
                        busy_at = Some(turn);
                        let turned = storage.with_suffix(|_| duties.turn(owner, now));
                        turned.expect("the capture mutex")
                    }
                    false => duties.turn(owner, now),
                };
                let stepped = early && duties.step_at != at;
                if busy_at == Some(turn) {
                    assert!(!stepped, "a step went out under the held capture mutex");
                } else if stepped && busy_at.is_some() && stepped_at.is_none() {
                    stepped_at = Some(turn);
                }
                if duties.open == Open::Opened && busy_at.is_none() {
                    churn.step(owner, storage, now);
                }
                let ended = busy_at.is_some_and(|at| turn >= at + 8) || turn > 4_000;
                exit.or(ended.then_some(Exit::Stopped))
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let busy_at = busy_at.expect("a need met the held capture mutex");
        assert_eq!(
            stepped_at,
            Some(busy_at + 1),
            "the step by need behind the busy sample, with the log at rest"
        );
    });
}

#[test]
fn a_step_by_need_that_wrote_nothing_holds_the_next_until_the_period() {
    let _reserve = plan_reserve_in_small();
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = step_duties_every(&stage, None, 1 << 40);
        let storage = stage.storage;
        let store = stage.store.clone();
        let mut churn = Churn::new();
        let (mut idle_at, mut later, mut turn) = (None::<u32>, 0_u32, 0_u32);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                turn += 1;
                let (early, at) = (now < duties.step_at, duties.step_at);
                let committed = shard_version(&store);
                if idle_at.is_none() && duties.open == Open::Opened && early {
                    let certified = storage.with_suffix(|log| log.recorded().certified).unwrap();
                    SUBMITTED.with(|submitted| submitted.set(Some((certified, certified))));
                }
                let exit = duties.turn(owner, now);
                SUBMITTED.with(|submitted| submitted.set(None));
                let stepped = early && duties.step_at != at;
                match idle_at {
                    None if stepped => {
                        assert_eq!(
                            shard_version(&store),
                            committed,
                            "the step wrote the record"
                        );
                        idle_at = Some(turn);
                    }
                    Some(_) => later += u32::from(stepped),
                    None => {}
                }
                if duties.open == Open::Opened {
                    churn.step(owner, storage, now);
                }
                let ended = idle_at.is_some_and(|at| turn >= at + 200) || turn > 4_000;
                exit.or(ended.then_some(Exit::Stopped))
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert!(idle_at.is_some(), "no step went out by need");
        assert_eq!(
            later, 0,
            "a step by need went out behind the one that wrote nothing"
        );
        assert!(!churn.refused.is_empty(), "the log refused no FILL");
        assert!(
            (churn.refused.iter())
                .all(|refused| *refused == FillPublishError::History(SuffixShort::Room)),
            "{:?}",
            churn.refused
        );
    });
}

#[test]
fn a_signal_the_log_raises_between_two_steps_reaches_the_duties_within_a_few_turns() {
    const FEW: u32 = 4;
    staged_over(warm_volume_certified(0), |mut stage| {
        stage.rounds.write_once(&layout());
        let mut duties = step_duties_every(&stage, None, 1 << 40);
        let storage = stage.storage;
        let store = stage.store.clone();
        let mut churn = Churn::new();
        let margin = wide().margin;
        let (mut raised, mut carried) = ([None::<u32>; 2], [None::<u32>; 2]);
        let (mut turn, mut idle) = (0_u32, false);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                turn += 1;
                let owed = storage.with_suffix(|log| log.publication_due(margin));
                let plant = owed.unwrap() && carried[0].is_none();
                if plant {
                    let certified = storage.with_suffix(|log| log.recorded().certified).unwrap();
                    SUBMITTED.with(|submitted| submitted.set(Some((certified, certified))));
                }
                let committed = shard_version(&store);
                let exit = duties.turn(owner, now);
                SUBMITTED.with(|submitted| submitted.set(None));
                if duties.open != Open::Opened {
                    return exit;
                }
                let signal = duties.suffix_due().unwrap_or_default();
                idle |= plant && duties.stepping && shard_version(&store) == committed;
                let log = storage
                    .with_suffix(|log| [log.publication_due(margin), log.handoff_due(margin)])
                    .unwrap();
                for (n, signal) in [signal.publication, signal.handoff].into_iter().enumerate() {
                    if signal && carried[n].is_none() {
                        carried[n] = Some(turn);
                    }
                    if log[n] && raised[n].is_none() {
                        raised[n] = Some(turn);
                    }
                }
                churn.step(owner, storage, now);
                let late = raised[1].is_some_and(|at| turn > at + 8 * FEW);
                let ended = carried.iter().all(Option::is_some) || late || turn > 4_000;
                exit.or(ended.then_some(Exit::Stopped))
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        for (n, signal) in ["publication", "handoff"].into_iter().enumerate() {
            let raised = raised[n].unwrap_or_else(|| panic!("the log raised no {signal} signal"));
            assert!(
                carried[n].is_some_and(|carried| carried <= raised + FEW),
                "the {signal} signal the log raised behind turn {raised} reached the duties at {:?}",
                carried[n]
            );
        }
        assert!(duties.roll_due(), "the signals set no bound");
        assert!(
            idle,
            "the step that carried the publication signal wrote the record"
        );
    });
}

#[test]
fn an_idle_tenure_sends_a_step_each_period_and_writes_its_shard_record_no_more() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = step_duties(&stage, None);
        let shared = stage.store.clone();
        let commits = || shared.0.borrow().commit_count(&Key::Shard(shard()));
        let (mut steps, mut sooner, mut settled) = (0_u32, 0_u32, None);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let at = duties.step_at;
                let exit = duties.turn(owner, now);
                if duties.open == Open::Opened && duties.step_at != at {
                    steps += 1;
                    sooner += u32::from(now < at);
                    if steps == 2 {
                        settled = Some(commits());
                    }
                }
                exit.or((steps >= 40).then_some(Exit::Stopped))
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(sooner, 0, "an idle log sent a step ahead of its period");
        assert_eq!(
            Some(commits()),
            settled,
            "an idle tenure wrote its shard record"
        );
    });
}

#[test]
fn a_step_the_store_left_unanswered_is_sent_again_behind_one_view_and_a_second_failure_holds_the_next_for_one_step_period()
 {
    const STEP: u64 = 8 * VIEW_US;
    const AT_ONCE: u64 = 4 * ROUND_US;
    let _reserve = plan_reserve_in_small();
    staged_over(warm_volume_certified(0), |mut stage| {
        let store = Unanswered::over(&stage.store, Arm::Timeout { commit: false });
        let armed = Rc::clone(&store.armed);
        let mut duties = step_duties_on(&stage, store, None, STEP);
        let storage = stage.storage;
        let mut churn = Churn::new();
        let (mut failed, mut views, mut steps) = (Vec::new(), Vec::new(), Vec::new());
        let mut arms = 0;
        let mut committed = None::<u64>;
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let (at, viewed, stepping) = (duties.step_at, duties.views, duties.stepping);
                if duties.open == Open::Opened && now < at && arms == 0 {
                    armed.set(true);
                    arms = 1;
                }
                let exit = duties.turn(owner, now);
                let adopted = stepping && !duties.stepping;
                if adopted && duties.step_refusal.is_some() {
                    failed.push((now, duties.step_refusal));
                    armed.set(arms == 1);
                    arms = 2;
                } else if adopted && !failed.is_empty() {
                    committed = committed.or(Some(now));
                }
                if !failed.is_empty() && duties.views != viewed {
                    views.push(now);
                }
                if !failed.is_empty() && duties.step_at != at {
                    steps.push((now, now < at));
                }
                if duties.open == Open::Opened {
                    churn.step(owner, storage, now);
                }
                let ended = committed.is_some_and(|at| now >= at + VIEW_US);
                exit.or(ended.then_some(Exit::Stopped))
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let unknown = Some(WriteRefused::Store(StoreError::Unknown));
        let &[(first, a), (second, b)] = &failed[..] else {
            panic!("the store left {failed:?} unanswered, and two steps were armed");
        };
        assert_eq!((a, b), (unknown, unknown));
        assert_eq!(
            views.first(),
            Some(&first),
            "the turn that adopted the first failure submitted no view, so one failed write closes the log's ends \
             for a view period"
        );
        let &[(again, early), (held, sooner), ..] = &steps[..] else {
            panic!("{steps:?}: one step behind the first failure and one behind the hold");
        };
        assert!(
            early && again <= first + AT_ONCE,
            "the step behind the first failure at {first} went out at {again}"
        );
        assert!(
            second <= again + AT_ONCE,
            "the second failure at {second} is no failure of the step sent at {again}"
        );
        assert!(
            views[1..].iter().all(|view| *view >= first + VIEW_US),
            "a view went out ahead of its period behind the second failure, so a store that fails each write for \
             load receives more than one view a period: {views:?} behind {first}"
        );
        assert!(
            !sooner && held >= again + STEP,
            "a step went out at {held}, ahead of the period behind the second failure's submit at {again}, so a \
             store that fails each write for load receives more than one step a period"
        );
        assert!(
            committed.is_some_and(|at| at > held),
            "the step of the period committed nothing"
        );
        assert!(!churn.refused.is_empty(), "the log refused no FILL");
        assert!(
            (churn.refused.iter())
                .all(|refused| *refused == FillPublishError::History(SuffixShort::Room)),
            "{:?}",
            churn.refused
        );
    });
}

fn step_of_both_ends_left_unanswered(commit: bool) {
    staged_over(warm_volume_certified(0), |mut stage| {
        let store = Unanswered::over(&stage.store, Arm::Timeout { commit });
        let armed = Rc::clone(&store.armed);
        let mut duties = step_duties_on(&stage, store, None, 1 << 40);
        let storage = stage.storage;
        let shared = stage.store.clone();
        let key = Key::Shard(shard());
        let own = |record: &ShardRecord, session: u64| {
            let chain = record.ancestry.as_slice();
            *(chain.iter().rfind(|suffix| suffix.session == session)).expect("the tenure's suffix")
        };
        let acknowledged = |session: u64| {
            let store = shared.0.borrow();
            let at = *store
                .acknowledged(&key)
                .last()
                .expect("an acknowledged commit");
            own(
                &ShardRecord::decode(&store.versions(&key)[at - 1].value).unwrap(),
                session,
            )
        };
        let mut churn = Churn::new();
        let mut quiet = None;
        let (mut lost, mut restored, mut settled) = (None, None, None);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let session = owner.tenure().get();
                let (early, stepping) = (now < duties.step_at, duties.stepping);
                if duties.open == Open::Opened && !stepping {
                    let ends = storage.with_suffix(|log| log.recorded()).unwrap();
                    quiet = Some((ends, shard_version(&shared)));
                    armed.set(early && lost.is_none());
                }
                let exit = duties.turn(owner, now);
                if duties.open != Open::Opened {
                    return exit;
                }
                let (log, head) = storage
                    .with_suffix(|log| (log.recorded(), log.head()))
                    .unwrap();
                let known = acknowledged(session);
                assert!(
                    head <= known.end && log.end <= known.end && log.certified <= known.certified,
                    "the head {head} and the log's {log:?} past the last acknowledged {known:?}"
                );
                let adopted = stepping && !duties.stepping;
                let acknowledged = shared.0.borrow().acknowledged(&key).len();
                match lost {
                    None if adopted && duties.step_refusal.is_some() => {
                        let refusal = duties.step_refusal;
                        assert_eq!(refusal, Some(WriteRefused::Store(StoreError::Unknown)));
                        let (ends, version) = quiet.expect("a turn ahead of the step");
                        assert_eq!(log, ends, "the unanswered write moved an end of the log");
                        let holds = own(&shard_record(&shared), session);
                        let raised = holds.end > ends.end && holds.certified > ends.certified;
                        assert_eq!(
                            (shard_version(&shared) != version, raised),
                            (commit, commit),
                            "the store holds {holds:?} beside the log's {ends:?}"
                        );
                        lost = Some((ends, now, acknowledged, shard_version(&shared)));
                    }
                    Some((ends, _, before, _)) if settled.is_none() && acknowledged > before => {
                        let holds = own(&shard_record(&shared), session);
                        assert_eq!(
                            (log.end, log.certified),
                            (holds.end, holds.certified),
                            "the log's ends behind the commit that follows the view"
                        );
                        assert!(
                            holds.end > ends.end && holds.certified > ends.certified,
                            "{holds:?} raises one end of {ends:?} at most"
                        );
                        settled = Some(now);
                    }
                    Some((ends, ..)) if settled.is_none() => {
                        assert_eq!(
                            log, ends,
                            "an end of the log moved ahead of an acknowledged commit"
                        );
                    }
                    _ => {}
                }
                if lost.is_some() && restored.is_none() {
                    restored = duties.read.as_ref().map(|read| (read.version(), now));
                }
                churn.step(owner, storage, now);
                exit.or(settled.map(|_| Exit::Stopped))
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let (_, lost, _, held) = lost.expect("the store left a step unanswered");
        let (read, at) = restored.expect("a view restored the duties' read");
        assert_eq!(read, held, "the view's read is the record the store holds");
        assert!(
            at <= lost + 4 * ROUND_US
                && settled.is_some_and(|settled| settled <= at + 4 * ROUND_US),
            "lost at {lost}, read at {at}, settled at {settled:?}"
        );
    });
}

#[test]
fn a_step_of_both_ends_the_store_left_unanswered_moves_no_end_of_the_log_until_the_step_behind_the_view_commits()
 {
    step_of_both_ends_left_unanswered(false);
}

#[test]
fn a_step_of_both_ends_that_committed_with_a_lost_reply_moves_no_end_of_the_log_until_the_step_behind_the_view_commits()
 {
    step_of_both_ends_left_unanswered(true);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Throttle {
    Requests,
    Writes,
    WritesInTen(u64),
}

#[derive(Clone)]
struct Throttling {
    inner: Shared,
    rule: Throttle,
    on: Rc<Cell<bool>>,
    draws: Rc<RefCell<Choices>>,
    /// While `on` is true, `counts` tracks shard and volume read attempts, write attempts, and throttled writes, in
    /// that order.
    counts: Rc<Cell<[u64; 3]>>,
}

impl Throttling {
    fn fails(&self, write: bool) -> bool {
        if !self.on.get() {
            return false;
        }
        let [reads, writes, failed] = self.counts.get();
        let fails = match self.rule {
            Throttle::Requests => true,
            Throttle::Writes => write,
            Throttle::WritesInTen(_) => write && self.draws.borrow_mut().next(10) == 0,
        };
        let (read, write) = (u64::from(!write), u64::from(write));
        let failed = failed + u64::from(fails) * write;
        self.counts.set([reads + read, writes + write, failed]);
        fails
    }
}

impl Store for Throttling {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        if matches!(key, Key::Shard(_) | Key::Volume(_)) && self.fails(false) {
            self.inner.0.borrow_mut().schedule(Arm::Unavailable);
        }
        self.inner.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        if matches!(key, Key::Shard(_) | Key::Volume(_)) && self.fails(true) {
            let arm = Arm::Throttled { commit: false };
            self.inner.0.borrow_mut().schedule(arm);
        }
        self.inner.write(key, write)
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

const BILLED: u64 = 40;

fn billed(rule: Throttle, periods: u64) -> (u64, u64, u64, u64) {
    let seed = match rule {
        Throttle::WritesInTen(seed) => seed,
        Throttle::Requests | Throttle::Writes => 0,
    };
    staged_over(warm_volume_certified(0), |mut stage| {
        let store = Throttling {
            inner: stage.store.clone(),
            rule,
            on: Rc::default(),
            counts: Rc::default(),
            draws: Rc::new(RefCell::new(Choices::of(seed))),
        };
        let (on, counts) = (Rc::clone(&store.on), Rc::clone(&store.counts));
        let mut duties = step_duties_on(&stage, store, None, VIEW_US);
        let storage = stage.storage;
        let shared = stage.store.clone();
        let commits = || shared.0.borrow().commit_count(&Key::Shard(shard())) as u64;
        let mut churn = Churn::new();
        let mut from = None::<(u64, u64)>;
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let stepping = duties.stepping;
                let exit = duties.turn(owner, now);
                if duties.open != Open::Opened {
                    return exit;
                }
                let committed = stepping && !duties.stepping && duties.step_refusal.is_none();
                if from.is_none() && committed && duties.lane().outstanding() == 0 {
                    from = Some((now, commits()));
                    on.set(true);
                }
                churn.step(owner, storage, now);
                let ended = from.is_some_and(|(from, _)| now >= from + periods * VIEW_US);
                if ended {
                    on.set(false);
                }
                exit.or(ended.then_some(Exit::Stopped))
            },
        );
        assert_eq!(served.exit, Exit::Stopped, "{rule:?}");
        let (_, before) = from.expect("a step committed");
        let [reads, writes, failed] = counts.get();
        (reads, writes, failed, commits() - before)
    })
}

fn within_the_rule((reads, _, failed, commits): (u64, u64, u64, u64), periods: u64) -> bool {
    let runs = failed.min(commits + 1);
    reads <= 2 * (periods + 1 + runs) && failed <= 2 * (commits + 1) + periods
}

#[test]
fn a_store_that_throttles_every_write_receives_one_view_and_one_step_a_view_period_and_one_of_each_more()
 {
    let bill @ (reads, writes, failed, commits) = billed(Throttle::Writes, BILLED);
    assert_eq!((failed, commits), (writes, 0), "{bill:?}");
    assert!(within_the_rule(bill, BILLED), "{bill:?}");
    let requests = reads + writes;
    assert!(
        (3 * (BILLED - 2)..=3 * BILLED + 6).contains(&requests),
        "{requests} requests in {BILLED} view periods: {bill:?}"
    );
}

#[test]
fn a_store_that_throttles_every_request_receives_one_view_a_view_period_and_one_step() {
    let bill @ (reads, writes, failed, commits) = billed(Throttle::Requests, BILLED);
    assert_eq!((writes, failed, commits), (1, 1, 0), "{bill:?}");
    assert!(within_the_rule(bill, BILLED), "{bill:?}");
    assert!(
        (2 * (BILLED - 1)..=2 * BILLED + 4).contains(&reads),
        "{reads} reads in {BILLED} view periods: {bill:?}"
    );
}

#[test]
fn a_store_that_throttles_one_write_in_ten_receives_one_view_more_for_each_run_of_failed_steps() {
    let mut steps = (0, 0);
    for seed in 1..=40 {
        let bill @ (_, _, failed, commits) = billed(Throttle::WritesInTen(seed), BILLED);
        assert!(within_the_rule(bill, BILLED), "seed {seed}: {bill:?}");
        steps = (steps.0 + failed, steps.1 + commits);
    }
    assert!(
        steps.0 >= 10 && steps.1 >= 100,
        "{steps:?} steps failed and committed"
    );
}

#[test]
fn a_due_step_goes_out_on_the_turn_of_a_listing_and_is_adopted_beside_it() {
    const WINDOW_US: u64 = 8 * ROUND_US;
    staged_over(warm_volume_certified(0), |mut stage| {
        let client = Client::open(stage.store.clone(), MemLog::default()).unwrap();
        let mut duties = Duties::new(
            (
                &HostGate::qualified(),
                crate::failover::reconcile::StandbyGate::qualified(),
            ),
            Lane::inline(client, stage.storage),
            records(),
            Some(Plane(Box::new(Listing::new(&Events::default())))),
            wide(),
            super::tests::periods().with_step(NonZeroU64::new(STEP_US).unwrap()),
        );
        let mut listing = None;
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let named =
                    (duties.read.as_ref()).is_some_and(|read| read.value().checkpoint.is_some());
                let begins = listing.is_none()
                    && duties.open == Open::Opened
                    && named
                    && duties.plane.is_some()
                    && duties.lane.outstanding() == 0
                    && now >= duties.step_at
                    && now + 2 * WINDOW_US < duties.view_at;
                if begins {
                    duties.listing_at = now;
                    duties.lane.inline_mut().hold();
                    listing = Some(now);
                }
                let exit = duties.turn(owner, now);
                let Some(at) = listing else {
                    return exit;
                };
                assert!(duties.plane.is_none(), "the listing is unadopted");
                if begins {
                    assert!(
                        duties.stepping,
                        "the step goes out on the turn of the listing"
                    );
                } else if !duties.stepping {
                    return Some(Exit::Stopped);
                }
                if now == at + WINDOW_US {
                    assert!(duties.lane.inline_mut().release());
                }
                assert!(now <= at + 2 * WINDOW_US, "the step is adopted");
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert!(
            listing.is_some(),
            "a listing and a step fell due on one turn"
        );
        assert_eq!(duties.step_refusal, None, "the step committed");
    });
}

/// A step that signals a due publication starts a capture pass by the next turn under a policy that is not due, and
/// every later start follows a step adopted since the last Publish that signalled one. The tenure's mutations then
/// reach the handoff margin, which sets `roll_due` with no exit; hits keep being served, and the log refuses a FILL
/// at the tenure's bound.
#[test]
fn a_due_publication_starts_a_pass_and_the_handoff_sets_roll_due_while_hits_are_served() {
    staged_over(warm_volume_certified(0), |mut stage| {
        stage.rounds.write_once(&layout());
        let mut duties = step_duties(&stage, Some(policy_every(NEVER)));
        let storage = stage.storage;
        let mut churn = Churn::new();
        let mut gets = Gets::default();
        let (mut due_at, mut started_at, mut rolled) = (None, None, None::<u64>);
        let (mut was_idle, mut fresh_due, mut seen_published, mut starts) = (true, false, 0, 0);
        let ended = Cell::new(false);
        let mut turn = 0;
        let mut bound = None;
        let mut at_bound = None;
        let mut counted = None;
        let mut above: Filling<'_> = None;
        let (mut above_published, mut above_at_bound) = (false, None);
        let mut refused_at_bound = None;
        let (served, _) = stage.serve_until(
            |rounds, _, stop| {
                gets.step(rounds, ended.get());
                if ended.get() && gets.served >= 3 {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                turn += 1;
                let (was_stepping, at) = (duties.stepping, duties.step_at);
                let exit = duties.turn(owner, now);
                assert_eq!(exit, None, "the bound raises no exit");
                if duties.open != Open::Opened {
                    return exit;
                }
                if above_published {
                    churn.step(owner, storage, now);
                } else {
                    tick_fills(storage, now);
                    if above.is_none() {
                        let reserved = reserve_at(storage, &object_key(61), CacheVersion(7), 4, 40);
                        above = reserved.ok().map(|fill| (fill, 0));
                    }
                    if above.is_some() {
                        let ended = fill(owner, storage, &mut above, (61, &content(61, 61)));
                        assert!(ended.is_none_or(|published| published.is_ok()));
                        above_published = ended.is_some();
                    }
                }
                // A turn adopts at most one completion: a Publish, or the step that held the set.
                let adopted = was_stepping && (!duties.stepping || duties.step_at != at);
                if published(&duties) != seen_published {
                    (seen_published, fresh_due) = (published(&duties), false);
                } else if adopted {
                    fresh_due |= duties.suffix_due().is_some_and(|due| due.publication);
                }
                if duties.suffix_due().is_some_and(|due| due.publication) && due_at.is_none() {
                    due_at = Some(turn);
                }
                let idle = idle(&duties);
                if was_idle && !idle {
                    starts += 1;
                    assert!(
                        fresh_due,
                        "a pass starts only on a publication due since the last Publish"
                    );
                }
                was_idle = idle;
                if due_at.is_some() && !idle && started_at.is_none() {
                    started_at = Some(turn);
                }
                if duties.roll_due() && rolled.is_none() {
                    assert!(duties.suffix_due().is_some_and(|due| due.handoff));
                    rolled = Some(turn);
                }
                let recorded = storage.with_suffix(|log| log.recorded()).unwrap();
                let head = storage.with_suffix(|log| log.head()).unwrap();
                bound = Some((head, recorded.start));
                let bounded = rolled.is_some() && churn.refusing >= 4;
                if bounded && head == recorded.start + region() && at_bound.is_none() {
                    let mut budget = WorkBudget::new(1 << 20);
                    let removal = owner.invalidate(&object_key(1), 4, &mut budget);
                    at_bound = Some((storage.probe_append(nanos(now)), removal.err()));
                    let before = owner.report().invalidations_unrecorded;
                    let interval = Interval::new(CacheVersion(3), CacheVersion(5)).unwrap();
                    let held = owner.invalidate_interval(&object_key(1), interval, 4, &mut budget);
                    let report = owner.report();
                    counted = Some((
                        held.err(),
                        report.invalidations_unrecorded - before,
                        report.invalidations_full,
                    ));
                    let mapped = |n: u8| {
                        storage.register().is_ok_and(|mut reader| {
                            let mut budget = WorkBudget::new(1 << 16);
                            reader.lookup(&object_key(n), 4, &mut budget).is_ok()
                        })
                    };
                    let fencing = owner.coverage_mut().expect("the tenure's fencing");
                    let admitted = fencing.admits(&object_key(1), CacheVersion(4));
                    refused_at_bound = Some((mapped(1), admitted, owner.held_invalidations()));
                    let kept = owner.invalidate_interval(&object_key(61), interval, 4, &mut budget);
                    let kept = kept.map(|held| held.map(|ended| ended.removed.is_none()));
                    let unrecorded =
                        owner.report().invalidations_unrecorded - report.invalidations_unrecorded;
                    above_at_bound = Some((kept, unrecorded, mapped(61)));
                }
                ended.set(at_bound.is_some());
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let (due_at, started_at) = (due_at.unwrap(), started_at.unwrap());
        assert!(starts >= 1);
        assert!(
            started_at <= due_at + 1,
            "the pass started by the next turn"
        );
        assert!(rolled.is_some(), "the handoff set roll_due");
        assert_eq!(
            churn.refused.last(),
            Some(&FillPublishError::History(SuffixShort::Room))
        );
        let (appended, removal) = at_bound.expect("the log reached the bound");
        assert_eq!(
            appended,
            Some(Err(SuffixRefusal::Exhausted)),
            "the log refuses at the bound"
        );
        assert_eq!(
            removal,
            Some(InvalidateError::History),
            "an INVALIDATE refuses at the bound"
        );
        assert_eq!(
            counted,
            Some((Some(InvalidateError::History), 1, 0)),
            "the owner counts the held INVALIDATE that the suffix refused, apart from a full held list"
        );
        assert_eq!(
            refused_at_bound,
            Some((true, true, 0)),
            "the refused INVALIDATE of versions 3 to 5 leaves object 1 mapped, version 4 of its key admitted and no \
             pair held"
        );
        assert_eq!(
            above_at_bound,
            Some((Ok(Some(true)), 0, true)),
            "at the bound an INVALIDATE of versions 3 to 5 over a resident at version 7 is held: it removes nothing, \
             appends no record and is not counted as refused"
        );
        let (head, start) = bound.unwrap();
        assert!(
            published(&duties) >= 1,
            "a settled Publish raised the capacity"
        );
        assert_eq!(
            head,
            start + region(),
            "the log stopped at the tenure's bound of J blocks"
        );
        assert!(gets.served >= 3, "hits are served at the bound");
    });
}

/// QuarantineUntilBarrier on a tenure whose second use has ended: the tenure's passes publish into every checkpoint
/// slot in turn. The start that follows is refused with `roll_due` set, the tenure keeps serving, and each capture
/// staged a slot no other capture of the tenure staged.
#[test]
fn a_tenure_that_used_every_checkpoint_slot_sets_roll_due_and_reuses_no_slot() {
    staged_over(warm_volume_certified(0), |mut stage| {
        stage.rounds.write_once(&layout());
        let mut duties = capture_duties_under(&stage, policy_every(1_000_000));
        let mut slots = Vec::new();
        let mut changed = 0;
        let mut stagers = std::collections::BTreeMap::new();
        let mut gets = Gets::default();
        let rolled = Cell::new(false);
        let (served, _) = stage.serve_until(
            |rounds, _, stop| {
                gets.step(rounds, rolled.get());
                if gets.served >= 3 {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                change_behind(&duties, owner, &mut changed);
                assert_eq!(exit, None);
                if let Some((counter, slot)) = pass_stage(&duties) {
                    match stagers.entry(slot) {
                        Entry::Vacant(stager) => {
                            stager.insert(counter);
                            slots.push(slot);
                        }
                        Entry::Occupied(stager) => {
                            assert_eq!(*stager.get(), counter, "slot {slot} staged by two captures")
                        }
                    }
                }
                rolled.set(duties.roll_due());
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert!(duties.roll_due());
        assert!(!duties.suffix_due().is_some_and(|due| due.handoff));
        assert!(duties.captures().refused >= Some(1));
        assert_eq!(
            slots.len(),
            layout().slots as usize,
            "the passes used every slot: {slots:?}"
        );
        assert_eq!(
            published(&duties),
            slots.len() as u64,
            "each staged slot took a committed Publish"
        );
    });
}

const CEILING_US: u64 = 8 * VIEW_US;

struct Ceilings {
    /// `starts` holds, for each pass, the microseconds from the first `Opened` turn to the turn the pass started.
    starts: Vec<u64>,
    /// `changed` measures microseconds from the first `Opened` turn to the turn that invalidated object 4.
    changed: Option<u64>,
    /// `looked` records `duties.views` at the end of the first post-removal turn that starts with the pass idle
    /// and `duties.capture_due(now) == Some(true)`.
    looked: Option<u64>,
    /// `viewed` records the count of completed views at the end of the turn that started the last pass.
    viewed: Option<u64>,
    published: u64,
    refused: Option<u64>,
    roll_due: bool,
}

/// Serves a warm tenure under a time ceiling of [`CEILING_US`] until `ceilings * CEILING_US` microseconds have
/// elapsed since the first `Opened` turn. When `change_after` is `Some(after)`, the tenure invalidates object 4 on
/// the first turn when `idle(&duties)` holds and at least `after * CEILING_US` microseconds have elapsed since the
/// first `Opened` turn. The removal appends one REMOVE record to the tenure's suffix.
fn ceilings_of_a_warm_tenure(
    ceilings: u64,
    change_after: Option<u64>,
    defer_blocks: u64,
) -> Ceilings {
    let mut left = None;
    staged_over(warm_volume_certified(0), |mut stage| {
        let policy = policy_every(CEILING_US * 1_000).deferring(defer_blocks);
        let mut duties = step_duties(&stage, Some(policy));
        let storage = stage.storage;
        let (mut opened, mut changed) = (None, None);
        let (mut looked, mut viewed) = (None, None);
        let (mut starts, mut running) = (Vec::new(), false);
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let looking = changed.is_some()
                    && looked.is_none()
                    && idle(&duties)
                    && duties.capture_due(now) == Some(true);
                let exit = duties.turn(owner, now);
                if duties.open != Open::Opened {
                    return exit;
                }
                if looking {
                    looked = Some(duties.views);
                }
                let since = now - *opened.get_or_insert(now);
                tick_fills(storage, now);
                if !idle(&duties) && !running {
                    starts.push(since);
                    viewed = Some(duties.views - u64::from(duties.viewing.is_some()));
                }
                running = !idle(&duties);
                let due = change_after.is_some_and(|after| since >= after * CEILING_US);
                if due && changed.is_none() && !running {
                    let mut budget = WorkBudget::new(1 << 20);
                    let invalidated = owner.invalidate(&object_key(4), 4, &mut budget);
                    let removed = invalidated.map(|invalidation| invalidation.removed.is_some());
                    assert_eq!(removed, Ok(true), "object 4 is resident");
                    changed = Some(since);
                }
                ended.set(since >= ceilings * CEILING_US);
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        left = Some(Ceilings {
            starts,
            changed,
            looked,
            viewed,
            published: published(&duties),
            refused: duties.captures().refused,
            roll_due: duties.roll_due(),
        });
    });
    left.expect("the tenure served")
}

#[test]
fn an_idle_tenure_starts_one_pass_in_sixty_ceilings_and_keeps_roll_due_clear() {
    let left = ceilings_of_a_warm_tenure(60, None, 0);
    assert_eq!(
        left.starts.len(),
        1,
        "the pass whose checkpoint names the tenure: {:?}",
        left.starts
    );
    assert!(left.starts[0] <= CEILING_US + VIEW_US, "{:?}", left.starts);
    assert_eq!(left.published, 1);
    assert_eq!(left.refused, Some(0));
    assert!(!left.roll_due);
}

#[test]
fn one_change_after_idle_ceilings_starts_the_next_pass_within_one_ceiling() {
    let left = ceilings_of_a_warm_tenure(12, Some(5), 0);
    let changed = left.changed.expect("the INVALIDATE ran");
    assert_eq!(
        left.starts.len(),
        2,
        "the first pass and the pass of the change: {:?}",
        left.starts
    );
    assert!(
        left.starts[1] > changed && left.starts[1] <= changed + CEILING_US + VIEW_US,
        "{:?} behind {changed}",
        left.starts
    );
    assert!(
        left.starts[1] >= left.starts[0] + 5 * CEILING_US,
        "the change waits for the fifth ceiling behind the first pass's start: {:?}",
        left.starts
    );
    let (looked, viewed) = (
        left.looked.expect("a due turn"),
        left.viewed.expect("a start"),
    );
    assert!(
        viewed > looked,
        "a view submitted behind the due turn completed ahead of the start: {viewed} views completed at the \
         start, {looked} submitted at the due turn"
    );
    assert_eq!(left.published, 2);
    assert_eq!(left.refused, Some(0));
    assert!(!left.roll_due);
}

#[test]
fn one_change_within_the_policy_s_blocks_starts_no_pass_at_the_ceilings_behind_it() {
    let left = ceilings_of_a_warm_tenure(12, Some(5), 1);
    let changed = left.changed.expect("the INVALIDATE ran");
    assert_eq!(
        left.starts.len(),
        1,
        "the pass whose checkpoint names the tenure and none behind the change at {changed}: {:?}",
        left.starts
    );
    assert!(left.starts[0] < changed, "{:?}", left.starts);
    assert_eq!(left.published, 1);
    assert_eq!(left.refused, Some(0));
    assert!(!left.roll_due);
}

/// With all checkpoint slots spent, `duties.views` has the same value when the start comes due and when
/// `roll_due` signals refusal.
#[test]
fn a_start_with_no_free_slot_behind_an_idle_ceiling_is_refused_ahead_of_any_later_view() {
    staged_over(warm_volume_certified(0), |mut stage| {
        stage.rounds.write_once(&layout());
        let mut duties = step_duties(&stage, Some(policy_every(CEILING_US * 1_000)));
        let storage = stage.storage;
        let (mut spent_at, mut changed) = (None, false);
        let (mut due_views, mut refused_views) = (None, None);
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let looking = changed
                    && due_views.is_none()
                    && idle(&duties)
                    && duties.capture_due(now) == Some(true);
                owe_each_slot(&mut duties);
                let exit = duties.turn(owner, now);
                if duties.open != Open::Opened {
                    return exit;
                }
                tick_fills(storage, now);
                if looking {
                    due_views = Some(duties.views);
                }
                if published(&duties) == u64::from(layout().slots) && idle(&duties) {
                    let since = now - *spent_at.get_or_insert(now);
                    if !changed && since >= 2 * CEILING_US {
                        let mut budget = WorkBudget::new(1 << 20);
                        let invalidated = owner.invalidate(&object_key(4), 4, &mut budget);
                        let removed =
                            invalidated.map(|invalidation| invalidation.removed.is_some());
                        assert_eq!(removed, Ok(true), "object 4 is resident");
                        changed = true;
                    }
                    ended.set(since >= 5 * CEILING_US);
                }
                if duties.roll_due() && refused_views.is_none() {
                    assert!(changed, "premise: the idle ceilings refuse no start");
                    refused_views = Some(duties.views);
                    ended.set(true);
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(duties.captures().refused, Some(1));
        assert!(
            due_views.is_some(),
            "premise: a ceiling came due behind the removal"
        );
        assert_eq!(
            refused_views, due_views,
            "the refused start waits for no view submitted behind the due turn"
        );
    });
}

/// A removal behind the tenure's first Publish makes the next time ceiling's start wait for a record view. The wait
/// reads the slot list and the log on its first turn and on the turn that starts the pass.
#[test]
fn a_view_wait_reads_the_log_on_its_first_turn_and_on_the_turn_of_its_release() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = step_duties(&stage, Some(policy_every(CEILING_US * 1_000)));
        let storage = stage.storage;
        let looks_of = |duties: &CaptureDuties<'_>| duties.capture.as_ref().unwrap().looks;
        let (mut changed, mut looks) = (false, Vec::new());
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let due = changed && idle(&duties) && duties.capture_due(now) == Some(true);
                let before = looks_of(&duties);
                let exit = duties.turn(owner, now);
                if duties.open != Open::Opened {
                    return exit;
                }
                tick_fills(storage, now);
                if due {
                    looks.push(looks_of(&duties) - before);
                    ended.set(!idle(&duties));
                }
                if published(&duties) == 1 && idle(&duties) && !changed {
                    let mut budget = WorkBudget::new(1 << 20);
                    let invalidated = owner.invalidate(&object_key(4), 4, &mut budget);
                    let removed = invalidated.map(|invalidation| invalidation.removed.is_some());
                    assert_eq!(removed, Ok(true), "object 4 is resident");
                    changed = true;
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(
            published(&duties),
            1,
            "the second pass started and has not published"
        );
        assert!(
            looks.len() >= 4,
            "premise: the wait spans turns between its first and its last: {looks:?}"
        );
        let (first, last) = (looks[0], looks[looks.len() - 1]);
        let between: u64 = looks[1..looks.len() - 1].iter().sum();
        assert_eq!(
            (first, between, last),
            (1, 0, 1),
            "the looks of the wait's first turn, of the turns between and of the turn that starts the pass; each \
             turn's looks: {looks:?}"
        );
    });
}

/// What a planted stage refusal left: `roll_due` and the refused count on the turn of the plant, the turn time the
/// refused pass ended, and the turn time the next pass started.
struct Planted {
    roll_due: bool,
    refused: Option<u64>,
    ended_at: u64,
    restarted_at: u64,
}

/// Plants `refusal` as a pass's refused stage on an opened tenure under a policy that is never due, then
/// serves until the next pass starts and three GETs completed. With `serving`, the refused pass served a publication
/// due at its start; otherwise the publication comes due on the turn of the plant, while the pass ends.
fn planted_stage(refusal: StageRefusal, serving: bool) -> Planted {
    let mut planted = None;
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = step_duties(&stage, Some(policy_every(NEVER)));
        let mut gets = Gets::default();
        let (mut plant, mut ended_at, mut restarted_at) = (None, None, None);
        let refused = Cell::new(false);
        let (served, _) = stage.serve_until(
            |rounds, _, stop| {
                gets.step(rounds, refused.get());
                if gets.served >= 3 && refused.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                let idle = idle(&duties);
                if plant.is_some() {
                    match (ended_at, idle) {
                        (None, true) => ended_at = Some(now),
                        (Some(_), false) if restarted_at.is_none() => restarted_at = Some(now),
                        _ => {}
                    }
                    refused.set(restarted_at.is_some());
                    return exit;
                }
                if duties.open == Open::Opened && !duties.writing && idle {
                    assert!(
                        !duties.roll_due(),
                        "the tenure is inside its bounds before the plant"
                    );
                    let capture = duties.capture.as_mut().unwrap();
                    (capture.publish_due, capture.serving_due) = (serving, serving);
                    let next = duties.stage_refused(1, refusal);
                    let capture = duties.capture.as_mut().unwrap();
                    (capture.pass, capture.publish_due) = (next, true);
                    plant = Some((duties.roll_due(), duties.captures().refused));
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let (roll_due, refused) = plant.unwrap();
        planted = Some(Planted {
            roll_due,
            refused,
            ended_at: ended_at.unwrap(),
            restarted_at: restarted_at.unwrap(),
        });
    });
    planted.unwrap()
}

/// A stage refused for placement, planted as the pass's refused stage, sets `roll_due` and counts a refused
/// stage; the tenure keeps serving, and the publication still due starts the next pass one view period after the
/// refused one ended.
#[test]
fn a_stage_refused_for_placement_sets_roll_due_and_the_tenure_keeps_serving() {
    let placement = PlacementRefusal::Entries {
        entries: 100,
        cap: 82,
    };
    let planted = planted_stage(
        StageRefusal::Reserve(ReserveRefusal::Placement(placement)),
        true,
    );
    assert!(planted.roll_due);
    assert_eq!(planted.refused, Some(1));
    assert!(
        planted.restarted_at >= planted.ended_at + VIEW_US,
        "the next pass waited one view period"
    );
}

/// A stage refused for memory counts a refused stage and does not set `roll_due`.
#[test]
fn a_stage_refused_for_memory_leaves_roll_due_clear() {
    let planted = planted_stage(StageRefusal::Memory, true);
    assert!(!planted.roll_due);
    assert_eq!(planted.refused, Some(1));
    assert!(
        planted.restarted_at >= planted.ended_at + VIEW_US,
        "the next pass waited one view period"
    );
}

/// A publication that comes due while a refused pass ends was not served by that pass, so the next pass starts on
/// the turn after it ended.
#[test]
fn a_publication_due_during_a_refused_pass_starts_the_next_pass_at_once() {
    let planted = planted_stage(StageRefusal::Memory, false);
    assert_eq!(
        planted.restarted_at,
        planted.ended_at + ROUND_US,
        "the next pass started on the next turn"
    );
}

/// A capture start refused for a reason other than a full slot pool counts a refused start and does not set
/// `roll_due`.
#[test]
fn a_start_refused_past_the_slot_bound_leaves_roll_due_clear() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = capture_duties_under(&stage, policy_bounded(1_000, 1));
        let (mut turns, mut free) = (0, false);
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                assert!(!duties.roll_due(), "roll_due is clear before the refusal");
                let exit = duties.turn(owner, now);
                free |= matches!(duties.possible, super::Set::Here(ref set) if set.free_slot().is_some());
                turns += 1;
                ended.set(duties.captures().refused >= Some(1) || turns > 3_000);
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert!(free, "a checkpoint slot was free");
        assert!(duties.captures().refused >= Some(1), "a start was refused");
        assert!(idle(&duties));
        assert!(!duties.roll_due());
    });
}

/// What a due step left when `writing` was planted clear beside a job that holds the set on the lane: whether the
/// step went out, the lane's outstanding jobs, and whether the set is on the owner thread.
type Beside = (bool, usize, bool);

/// Calls `step` on duties whose lane holds a job's completion, with `writing` planted clear.
fn step_beside(duties: &mut CaptureDuties<'_>, owner: &TestOwner<'_>, now: u64) -> Beside {
    let at = duties.step_at;
    duties.writing = false;
    duties.step(owner, now + VIEW_US, &mut Vec::new());
    let submitted = duties.stepping || duties.step_at != at;
    (submitted, duties.lane.outstanding(), duties.set_here())
}

/// With `writing` planted clear while a Publish holds the set on the lane, a due step waits for the idle lane: it
/// submits nothing and leaves the set with the Publish.
#[test]
fn a_step_due_beside_an_outstanding_publish_waits_for_the_idle_lane() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = capture_duties_under(&stage, policy_every(1_000_000));
        duties.lane.inline_mut().hold();
        let mut left = None;
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let exit = duties.turn(owner, now);
                let publishing = matches!(
                    duties.capture.as_ref().unwrap().pass,
                    Pass::Publishing { .. }
                );
                if !publishing {
                    duties.lane.inline_mut().release();
                    return exit;
                }
                left = Some(step_beside(&mut duties, owner, now));
                Some(Exit::Stopped)
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(left, Some((false, 1, false)));
    });
}

/// Control for PossNamedCoversStore, planted: a step that goes out on an idle lane while the set is away fails the
/// single-holder check.
#[test]
fn a_step_over_a_set_that_is_away_fails_the_single_holder_check() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = step_duties(&stage, None);
        let mut failure = None;
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let exit = duties.turn(owner, now);
                let named =
                    (duties.read.as_ref()).is_some_and(|read| read.value().checkpoint.is_some());
                let idle = duties.lane.outstanding() == 0 && duties.set_here();
                if !(duties.open == Open::Opened && named && idle) {
                    return exit;
                }
                let away = duties.take_set();
                let planted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    duties.step(owner, now + VIEW_US, &mut Vec::new());
                }));
                duties.returned(away);
                failure = planted
                    .err()
                    .and_then(|panic| panic.downcast::<&str>().ok());
                Some(Exit::Stopped)
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let failure = failure.expect("the planted step fails");
        assert!(failure.starts_with("PossNamedCoversStore"), "{failure}");
    });
}

/// The seeded cycles' choices: the state starts at `m ^ (m >> 31)` with its low bit set, for the wrapping product
/// `m = (seed ^ 0x9e37_79b9_7f4a_7c15) * 0xbf58_476d_1ce4_e5b9`; each draw advances an xorshift64 step (shifts 13, 7,
/// 17) and returns `state % below`. A change to the constants or the draw sites remaps every seed, and the identity
/// each seed line prints changes with it.
pub(super) struct Choices(u64);

impl Choices {
    pub(super) fn of(seed: u64) -> Self {
        let mixed = (seed ^ 0x9e37_79b9_7f4a_7c15).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        Self((mixed ^ (mixed >> 31)) | 1)
    }

    pub(super) fn next(&mut self, below: u64) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x % below
    }
}

/// The object keys the seeded cycles check, fill and invalidate: the warm volume's objects 1 to 4 and 5 to 12.
pub(super) const KEYS: std::ops::RangeInclusive<u8> = 1..=12;

/// The turns one cycle may take before it reports a stall, below the stage's round bound.
const CYCLE_TURNS: u64 = 15_000;

pub(super) type Held = std::collections::BTreeMap<u8, Vec<u8>>;

/// Judges the GET of object `n`, which ended `outcome` with `bytes`, against `held`: `Err` names the object with
/// what was served and what `held` holds for it, the GET's ending when it neither completed nor answered missing, or
/// the count of the bytes an answer of missing surfaced: a missing answer serves no byte.
pub(super) fn judged(
    held: &Held,
    (n, outcome, bytes): (u8, Fetched, Vec<u8>),
) -> Result<(), String> {
    let wanted = held.get(&n);
    let got = match outcome {
        Fetched::Complete => Some(bytes),
        Fetched::Missing if bytes.is_empty() => None,
        Fetched::Missing => {
            let surfaced = bytes.len();
            return Err(format!(
                "object {n}: answered missing after {surfaced} bytes"
            ));
        }
        other => return Err(format!("object {n}: the GET ended {other:?}")),
    };
    match got.as_ref() == wanted {
        true => Ok(()),
        false => Err(format!("object {n}: served {got:?}, held {wanted:?}")),
    }
}

/// The counts one seed's cycles reach, and an FNV-1a digest of the objects every cycle held at its end.
pub(super) struct Reached {
    pub(super) publications: u64,
    pub(super) fills: u64,
    pub(super) removals: u64,
    pub(super) checks: u64,
    /// The cycles whose stop left the record a certified suffix block above its cut that the next cycle loaded.
    pub(super) suffix_loads: u64,
    /// Counts the cycles whose stop leaves a tail ([`leaves_tail`]).
    pub(super) tails: u64,
    pub(super) identity: u64,
}

impl Default for Reached {
    fn default() -> Self {
        Self {
            publications: 0,
            fills: 0,
            removals: 0,
            checks: 0,
            suffix_loads: 0,
            tails: 0,
            identity: 0xcbf2_9ce4_8422_2325,
        }
    }
}

impl Reached {
    fn fold(&mut self, held: &Held) {
        for (key, bytes) in held {
            for byte in std::iter::once(key).chain(bytes) {
                self.identity = (self.identity ^ u64::from(*byte)).wrapping_mul(0x100_0000_01b3);
            }
        }
    }
}

/// The bytes the `fill`th FILL of the seed writes for object `n`: the key's metadata prefix, then a body that opens
/// with `0xa5`, a byte no warm object's body holds, and carries the fill number, so a refill differs from the warm
/// object and from the key's earlier fills.
pub(super) fn versioned(n: u8, fill: u64) -> Vec<u8> {
    let mut body = [0xa5; 40];
    body[1..9].copy_from_slice(&fill.to_le_bytes());
    [&object_key(n)[..4], &body[..]].concat()
}

/// What one cycle left: the volume, the checkpoint the record names at the end, and whether the record holds a
/// certified suffix block above its cut.
pub(super) type Cycled = ((Shared, Media), Option<NamedCheckpoint>, bool);

/// One restart cycle over `volume`: the tenure first checks that every object of `held` serves exactly its bytes and
/// every other key of [`KEYS`] answers missing, then fills and invalidates under the seed's choices, publishes,
/// mutates again into the suffix, and stops once its suffix is durable. A FILL whose begin or reservation the
/// storage refuses, of any kind, and a FILL publish or an INVALIDATE the suffix refuses `History` draw the next
/// mutation uncounted; any other publish or INVALIDATE refusal, and an INVALIDATE of a held object that removes
/// nothing, fails the cycle; in a rolling cycle a FILL publish or an INVALIDATE the owner's drain refuses `Closed`
/// also draws the next mutation uncounted. `held` then holds the objects the tenure's published FILLs wrote and its
/// INVALIDATEs left, as the owner's index removed them.
pub(super) fn cycle(
    volume: (Shared, Media),
    held: &mut Held,
    choices: &mut Choices,
    reached: &mut Reached,
) -> Result<Cycled, String> {
    run_cycle(volume, held, choices, reached, None)
}

/// [`cycle`] whose tenure, with `roll` set, rolls instead: it mutates until the roll that `roll` raises ends the
/// tenure with [`Rerun::Planned`](crate::host::Rerun::Planned).
pub(super) fn run_cycle(
    volume: (Shared, Media),
    held: &mut Held,
    choices: &mut Choices,
    reached: &mut Reached,
    roll: Option<super::roll_tests::Trigger>,
) -> Result<Cycled, String> {
    let as_owner = crate::host::recover_tests::Identity::owner();
    let registry = crate::host::recover_tests::own_holds();
    run_cycle_as((as_owner, registry), volume, (held, choices, reached), roll)
}

/// [`run_cycle`] by the host `identity` names, over the reservation table `registry`, which the cycle leaves as its
/// tenure left it. A tenure whose teardown keeps its owner, or shuts it down on another proof than every device
/// command returned, fails the cycle.
pub(super) fn run_cycle_as(
    (identity, registry): (
        crate::host::recover_tests::Identity,
        crate::storage::gate_fixture::Control,
    ),
    volume: (Shared, Media),
    (held, choices, reached): (&mut Held, &mut Choices, &mut Reached),
    roll: Option<super::roll_tests::Trigger>,
) -> Result<Cycled, String> {
    use super::roll_tests::Trigger;
    let requested = matches!(
        roll,
        Some(
            Trigger::Transfer
                | Trigger::StrayedTransfer
                | Trigger::Requested
                | Trigger::RequestedClosed
        )
    );
    let _reserve = plan_reserve_in_small();
    crate::host::serve::loop_tests::staged_restart_as(identity, (volume, registry), |mut stage| {
        if roll.is_some_and(|roll| roll != Trigger::Transfer) {
            stage.rounds.write_once(&layout());
        }
        let policy = roll.map_or(1_000_000, Trigger::period);
        let mut duties = step_duties_for(&stage, Some(policy_every(policy)), identity.host);
        duties.period_only = CYCLE_PERIOD_ONLY.with(Cell::get);
        if let Some(flush_ns) = CYCLE_FLUSH_NS.with(Cell::get) {
            duties.bounds.limits.flush_ns =
                u32::try_from(flush_ns).expect("the interval fits 32 bits");
        }
        if roll.is_some_and(|roll| roll != Trigger::Abrupt && roll != Trigger::RequestedClosed) {
            duties = duties.rolling(super::roll_tests::deadline(), super::roll_tests::least_us());
        }
        if requested {
            duties = duties.requesting(super::transfer_tests::key(), super::roll_tests::deadline());
        }
        let mut planted = false;
        let storage = stage.storage;
        let store = stage.store.clone();
        let keys: Vec<u8> = KEYS.collect();
        let mut checked = 0;
        let mut pending: Option<(u8, RequestId, Vec<u8>)> = None;
        let mut failure = None;
        let refused = RefCell::new(None::<String>);
        let (mut mutations, mut published_at) = (0, None);
        let mut filling: Filling<'_> = None;
        let mut target = None::<(u8, Vec<u8>)>;
        let (checks_done, ended, stalled) = (Cell::new(false), Cell::new(false), Cell::new(false));
        let exited = Cell::new(None::<(String, u64, Option<u64>)>);
        let expected = held.clone();
        let mut turns = 0;
        let (served, _) = stage.serve_until(
            |rounds, _, stop| {
                if !checks_done.get() {
                    let active = rounds.client.borrow().state() == SessionState::Active;
                    if active && pending.is_none() && checked < keys.len() {
                        let n = keys[checked];
                        pending = Some((n, rounds.get(n), Vec::new()));
                    }
                    if let Some((n, id, bytes)) = pending.as_mut()
                        && let Some(outcome) = rounds.fetched_late(*id, bytes)
                    {
                        let got = (*n, outcome, std::mem::take(bytes));
                        if let Err(mismatch) = judged(&expected, got) {
                            failure.get_or_insert(mismatch);
                        }
                        checked += 1;
                        pending = None;
                        checks_done.set(checked == keys.len());
                    }
                }
                if let Some(refusal) = refused.borrow_mut().take() {
                    failure.get_or_insert(refusal);
                }
                if stalled.get() {
                    failure.get_or_insert(format!("the cycle stalled past {CYCLE_TURNS} turns"));
                }
                if ended.get() || failure.is_some() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                if roll == Some(Trigger::Slot) {
                    owe_each_slot(&mut duties);
                }
                let exit = duties.turn(owner, now);
                let planned = exit == Some(Exit::Rerun(crate::host::Rerun::Planned));
                let transferred = roll == Some(Trigger::Transfer) && exit == Some(Exit::Stopped);
                if planned || transferred {
                    let report = owner.authority_report();
                    let withdrawn = (report.state, report.withdrawal, report.flip);
                    let position =
                        storage.with_suffix(|log| (log.idle(), log.head(), log.durable()));
                    let durable = match position {
                        Ok((true, head, durable)) if head == durable => Some(durable),
                        _ => None,
                    };
                    exited.set(Some((
                        format!("{withdrawn:?} at {position:?}"),
                        owner.tenure().get(),
                        durable,
                    )));
                }
                turns += 1;
                stalled.set(turns > CYCLE_TURNS);
                tick_fills(storage, now);
                // A closed log never opens, so its request arrives once a capture start found no free slot.
                if roll == Some(Trigger::RequestedClosed)
                    && checks_done.get()
                    && duties.roll_due()
                    && !planted
                {
                    planted = Trigger::RequestedClosed.plant(&mut duties);
                }
                if !checks_done.get() || duties.open != Open::Opened || ended.get() {
                    return exit;
                }
                if let Some(trigger) = roll
                    && mutations >= 4
                    && !planted
                {
                    planted = trigger.plant(&mut duties);
                    let rests = storage.with_suffix(|log| !log.idle()) == Ok(true);
                    CYCLE_RESTING.with(|resting| resting.set(resting.get() + u32::from(planted && rests)));
                }
                if published_at.is_none() && mutations >= 4 && published(&duties) > 0 {
                    published_at = Some((mutations, published(&duties)));
                }
                let behind = published_at.map(|(at, first)| (mutations - at, published(&duties) - first));
                let finished = behind.is_some_and(|(mutated, _)| mutated >= 5);
                let certified = |store: &Shared| {
                    let record = shard_record(store);
                    let end = (record.ancestry.as_slice().last()).map(|suffix| suffix.certified);
                    settled_end(storage).is_some_and(|durable| end >= Some(durable))
                };
                let owed = behind.is_none_or(|(mutated, passes)| match mutated {
                    0..=2 => mutated as u64 <= passes || duties.roll_due(),
                    3 => true,
                    _ => certified(&store),
                });
                let mutating = roll.is_some() || !finished && owed;
                let before = held.len();
                // A rolling tenure's drain refuses FILLs and then INVALIDATEs `Closed`.
                let draining = |owner: &TestOwner<'_>| {
                    let withdrawn = owner.authority_report().state != State::Serving;
                    roll.is_some() && (owner.draining().is_some() || withdrawn)
                };
                if mutating {
                    let (n, payload) = target.get_or_insert_with(|| {
                        let n = keys[choices.next(keys.len() as u64) as usize];
                        (n, versioned(n, reached.fills))
                    });
                    let n = *n;
                    match held.entry(n) {
                        Entry::Occupied(object) => {
                            let mut budget = WorkBudget::new(1 << 20);
                            match owner.invalidate(&object_key(n), 4, &mut budget) {
                                Ok(removal) if removal.removed.is_some() => {
                                    object.remove();
                                    reached.removals += 1;
                                    mutations += 1;
                                }
                                Ok(_) => {
                                    refused.replace(Some(format!(
                                        "object {n}: the INVALIDATE of a held object removed nothing"
                                    )));
                                }
                                Err(InvalidateError::History) => {}
                                Err(InvalidateError::Closed) if draining(owner) => {}
                                Err(other) => {
                                    refused.replace(Some(format!(
                                        "object {n}: the INVALIDATE refused {other:?}"
                                    )));
                                }
                            }
                            target = None;
                        }
                        Entry::Vacant(object) => {
                            match fill(owner, storage, &mut filling, (n, payload)) {
                                None if filling.is_none() => target = None,
                                None => {}
                                Some(Ok(())) => {
                                    object.insert(payload.clone());
                                    reached.fills += 1;
                                    mutations += 1;
                                    target = None;
                                }
                                Some(Err(FillPublishError::History(_))) => target = None,
                                Some(Err(FillPublishError::Closed)) if draining(owner) => {
                                    target = None;
                                }
                                Some(Err(other)) => {
                                    refused.replace(Some(format!(
                                        "object {n}: the FILL refused {other:?}"
                                    )));
                                    target = None;
                                }
                            }
                        }
                    }
                }
                let abrupt = roll == Some(super::roll_tests::Trigger::Abrupt);
                if abrupt && duties.roll_due() && held.len() != before {
                    // The planted abrupt roll withdraws in the turn of an acknowledged mutation, before its block seals.
                    owner.authority_event(Event::Withdraw(Cause::Planned), now);
                    return Some(Exit::Rerun(crate::host::Rerun::Planned));
                }
                let stopped = roll.is_none() && finished && settled_end(storage).is_some();
                let tenure = owner.tenure().get();
                if stopped
                    && !ended.get()
                    && leaves_tail(&shard_record(&store), tenure, settled_end(storage))
                {
                    reached.tails += 1;
                }
                ended.set(stopped);
                exit
            },
        );
        reached.checks += checked as u64;
        if let Some(failure) = failure {
            return Err(failure);
        }
        let ending = match roll {
            Some(Trigger::Transfer) | None => Exit::Stopped,
            Some(_) => Exit::Rerun(crate::host::Rerun::Planned),
        };
        if served.exit != ending {
            return Err(format!("the tenure ended {:?}", served.exit));
        }
        match &served.teardown {
            Ok(shutdown) if shutdown.proof == crate::storage::Quiesced::AllReturned => {}
            Ok(shutdown) => {
                return Err(format!("the tenure shut down on {:?}", shutdown.proof));
            }
            Err(kept) => {
                return Err(format!("the teardown kept the owner under {:?}", kept.1));
            }
        }
        // `AllReturned` is the owner's proof; the device double counts the commands it still holds.
        let device = &stage.rounds.control;
        let (pending, outstanding) = (device.pending(), device.outstanding());
        if (pending, outstanding) != (0, 0) {
            return Err(format!(
                "the tenure shut down over {pending} pending and {outstanding} outstanding device commands"
            ));
        }
        if roll.is_some_and(|roll| roll != super::roll_tests::Trigger::Abrupt) {
            let Some((withdrawn, session, durable)) = exited.take() else {
                return Err("the roll ended with no planned exit turn".to_owned());
            };
            let planned = format!("{:?}", (State::Withdrawn, Some(Cause::Planned), None::<()>));
            let Some(durable) = durable.filter(|_| withdrawn.starts_with(&planned)) else {
                return Err(format!("the roll exited under {withdrawn}"));
            };
            let record = shard_record(&stage.store);
            let own = (record.ancestry.as_slice().iter()).find(|suffix| suffix.session == session);
            let certified = own.map_or(record.cut, |own| own.certified);
            if matches!(roll, Some(Trigger::Closed | Trigger::RequestedClosed)) {
                // A tenure whose log stayed closed appended nothing, so the record holds no suffix of its session.
                if own.is_some() {
                    return Err(format!("the closed-log roll left an own suffix {own:?}"));
                }
            } else if certified != durable {
                return Err(format!(
                    "the roll withdrew at durable end {durable} over a record certifying {certified}"
                ));
            }
        }
        reached.publications += published(&duties);
        reached.fold(held);
        let record = shard_record(&stage.store);
        let suffixed = (record.ancestry.as_slice().iter())
            .any(|suffix| suffix.certified > suffix.start.max(record.cut));
        Ok((
            (stage.store.clone(), stage.media.clone()),
            record.checkpoint,
            suffixed,
        ))
    })
}

/// Whether a stop of `tenure` at the durable end `durable` leaves a block that only a replay past the certified end
/// reads: a block of the tenure's own reserved range at or above the range's start, the published cut and the
/// certified end. A block under the cut is in the checkpoint, so a load that leaves the tail out serves its objects. A
/// replay stops at the reserved end.
fn leaves_tail(record: &ShardRecord, tenure: u64, durable: Option<u64>) -> bool {
    let own = (record.ancestry.as_slice().last()).filter(|suffix| suffix.session == tenure);
    own.zip(durable).is_some_and(|(own, durable)| {
        own.start.max(own.certified).max(record.cut) < durable.min(own.end)
    })
}

/// The rows are `(start, certified, end)` of the tenure's suffix, the cut and the durable end.
#[test]
fn a_stop_leaves_a_tail_only_where_a_block_stands_above_the_cut_and_the_certified_end() {
    let rows = [
        ((30, 40, 45), 20, 41, true),
        ((30, 40, 45), 40, 41, true),
        ((30, 40, 45), 41, 41, false),
        ((30, 41, 45), 20, 41, false),
        ((41, 41, 45), 20, 41, false),
        ((20, 40, 45), 41, 42, true),
        ((30, 40, 41), 20, 42, true),
        ((20, 45, 45), 0, 46, false),
    ];
    for ((start, certified, end), cut, durable, leaves) in rows {
        let own = Suffix {
            session: 9,
            start,
            certified,
            end,
        };
        let record = ShardRecord {
            cut,
            ancestry: Ancestry::new(&[own]).expect("one suffix"),
            ..crate::failover::restart::tests::shard_record(3)
        };
        let row = format!("{own:?}, cut {cut}, durable end {durable}");
        assert_eq!(leaves_tail(&record, 9, Some(durable)), leaves, "{row}");
        assert!(
            !leaves_tail(&record, 8, Some(durable)),
            "{row}: another tenure"
        );
        assert!(!leaves_tail(&record, 9, None), "{row}: a log at work");
    }
}

/// The objects the warm volume holds: 1 to 4, object 2 as the predecessor's suffix replaced it.
pub(super) fn warm_objects() -> Held {
    (1..=4).map(|n| (n, replaced(n))).collect()
}

/// Runs cycle `at` of seed `seed`, and tags its failure, a returned mismatch or a panic with the panic's location
/// and text, with the seed and the cycle.
fn contained<T>(
    (seed, at): (u64, usize),
    run: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    crate::sim::unwind::caught(run)
        .unwrap_or_else(|panic| Err(format!("panicked at {panic}")))
        .map_err(|failure| format!("seed {seed} cycle {at}: {failure}"))
}

/// Seeds `seeds`, each `cycles` same-host restarts through `recover`, `bring_up`, `serve` and `Duties` with a
/// publishing owner: every cycle's warm load must serve exactly the objects the earlier tenures held, from
/// the published cut and the suffix over it, and every cycle must end with the record naming a checkpoint later
/// than the one it loaded. Returns one line per seed and a summary line, or the first mismatch or panic with its
/// seed and cycle.
pub(crate) fn publishing_cycles(
    seeds: std::ops::RangeInclusive<u64>,
    cycles: usize,
) -> Result<Vec<String>, String> {
    let mut lines = Vec::new();
    let (mut publications, mut fills, mut removals, mut checks) = (0, 0, 0, 0);
    for seed in seeds.clone() {
        let _run = crate::storage::device::sim::Run::hold(seed);
        let mut choices = Choices::of(seed);
        let mut held = warm_objects();
        let mut reached = Reached::default();
        let mut volume = warm_volume_certified(0);
        let mut loaded = shard_record(&volume.0).checkpoint;
        let mut tail_loads = 0;
        for at in 0..cycles {
            let tails = reached.tails;
            let (next, named, suffixed) = contained((seed, at), || {
                cycle(volume, &mut held, &mut choices, &mut reached)
            })?;
            let later = |named: NamedCheckpoint| {
                loaded.is_none_or(|loaded| {
                    (named.session, named.capture) > (loaded.session, loaded.capture)
                })
            };
            if !named.is_some_and(later) {
                return Err(format!(
                    "seed {seed} cycle {at}: the record names {named:?} after {loaded:?}"
                ));
            }
            if suffixed && at + 1 < cycles {
                reached.suffix_loads += 1;
            }
            if reached.tails > tails && at + 1 < cycles {
                tail_loads += 1;
            }
            (volume, loaded) = (next, named);
        }
        if cycles > 1 && tail_loads == 0 {
            return Err(format!(
                "seed {seed}: no cycle loaded a durable suffix record above the certified end"
            ));
        }
        lines.push(format!(
            "publishing: seed {seed} cycles {cycles}: every warm load held the published cut plus the suffix; \
             publications {}; fills {}; removals {}; checks {}; suffix loads {}; identity {:016x}",
            reached.publications,
            reached.fills,
            reached.removals,
            reached.checks,
            reached.suffix_loads,
            reached.identity
        ));
        publications += reached.publications;
        fills += reached.fills;
        removals += reached.removals;
        checks += reached.checks;
    }
    lines.push(format!(
        "publishing: {} seeds of {cycles} restarts; publications {publications}; fills {fills}; removals {removals}; \
         checks {checks}",
        seeds.count(),
    ));
    Ok(lines)
}

/// Two seeds of two restart cycles each pass with their pinned lines, with the recovery helpers inline as the
/// worker runs them, so the nightly family's driver and its schedule run in the workspace lane.
#[test]
fn two_seeded_restart_cycles_load_the_published_cut_plus_the_suffix() {
    let lines = crate::host::serve::tests::inline(|| publishing_cycles(1..=2, 2))
        .unwrap_or_else(|failure| panic!("{failure}"));
    assert_eq!(lines, PINNED, "{lines:#?}");
}

/// How a control alters the driver's expectation of one object that its first cycle changed.
#[derive(Clone, Copy)]
enum Altered {
    /// An object the cycle invalidated stays expected, with its warm bytes.
    Kept,
    /// An object the cycle filled is no longer expected.
    Dropped,
    /// An object the cycle filled stays expected, with its last byte changed.
    Rewritten,
}

/// One cycle of seed 1 from the warm volume, then a second cycle whose expectation is altered as `how` says for the
/// first object of [`KEYS`] that the first cycle changed that way. Returns the object, the second cycle's failure,
/// the objects as the first cycle left them and the altered expectation. A seed whose first cycle changes no such
/// object fails the caller.
fn cycle_after_altered_expectation(how: Altered) -> (u8, String, Held, Held) {
    crate::host::serve::tests::inline(|| {
        let mut choices = Choices::of(1);
        let mut reached = Reached::default();
        let mut held = warm_objects();
        let (volume, ..) = cycle(
            warm_volume_certified(0),
            &mut held,
            &mut choices,
            &mut reached,
        )
        .unwrap_or_else(|failure| panic!("{failure}"));
        let (warm, left) = (warm_objects(), held.clone());
        let changed = (KEYS.clone())
            .find(|n| match how {
                Altered::Kept => warm.contains_key(n) && !left.contains_key(n),
                Altered::Dropped | Altered::Rewritten => left
                    .get(n)
                    .is_some_and(|filled| warm.get(n) != Some(filled)),
            })
            .expect("the cycle changed an object in this direction");
        match how {
            Altered::Kept => {
                held.insert(changed, warm[&changed].clone());
            }
            Altered::Dropped => {
                held.remove(&changed);
            }
            Altered::Rewritten => {
                let bytes = held.get_mut(&changed).expect("the cycle holds the object");
                *bytes.last_mut().expect("an object holds bytes") ^= 1;
            }
        }
        let expected = held.clone();
        let failed = cycle(volume, &mut held, &mut choices, &mut reached);
        (
            changed,
            failed.err().expect("the check fails"),
            left,
            expected,
        )
    })
}

/// Control for the seeded cycles' check: after a cycle that published and mutated into its suffix, an expectation
/// that keeps an object the cycle invalidated fails the next cycle by the whole text of the check's comparison for
/// that object, served nothing and held with its warm bytes. A GET that ends another way and a refused or empty
/// mutation of the object fail with other texts, so they do not pass for the comparison.
#[test]
fn a_cycle_expecting_other_than_the_tenures_acknowledged_fails_its_check() {
    let (changed, failure, _, expected) = cycle_after_altered_expectation(Altered::Kept);
    let held = &expected[&changed];
    assert_eq!(
        failure,
        format!("object {changed}: served None, held Some({held:?})")
    );
}

/// Control for the second form of the same comparison: an expectation that drops an object the cycle filled fails
/// the next cycle by the whole text of the comparison for that object, served the cycle's fill and held by nothing.
#[test]
fn a_cycle_expecting_a_published_fill_dropped_fails_its_check() {
    let (changed, failure, left, _) = cycle_after_altered_expectation(Altered::Dropped);
    let served = &left[&changed];
    assert_eq!(
        failure,
        format!("object {changed}: served Some({served:?}), held None")
    );
}

/// Control for the third form of the same comparison: an expectation that holds other bytes for an object the cycle
/// filled fails the next cycle by the whole text of the comparison for that object, served the cycle's fill and held
/// with the other bytes.
#[test]
fn a_cycle_expecting_other_bytes_of_a_published_fill_fails_its_check() {
    let (changed, failure, left, expected) = cycle_after_altered_expectation(Altered::Rewritten);
    let (served, held) = (&left[&changed], &expected[&changed]);
    assert_eq!(
        failure,
        format!("object {changed}: served Some({served:?}), held Some({held:?})")
    );
}

/// A panic in a cycle reaches the driver as a failure tagged with its seed and cycle that keeps the panic's text.
#[test]
fn a_panic_in_a_cycle_fails_with_its_seed_and_cycle() {
    let failed = contained((3, 5), || -> Result<(), String> {
        panic!("bring-up ended {}", 7)
    });
    let failure = failed.expect_err("the panic fails the cycle");
    assert!(
        failure.starts_with("seed 3 cycle 5: panicked at "),
        "{failure}"
    );
    assert!(failure.ends_with("bring-up ended 7"), "{failure}");
}

const PINNED: [&str; 3] = [
    "publishing: seed 1 cycles 2: every warm load held the published cut plus the suffix; publications 6; fills 10; \
     removals 8; checks 24; suffix loads 1; identity 53a35b9bb1531e3d",
    "publishing: seed 2 cycles 2: every warm load held the published cut plus the suffix; publications 6; fills 9; \
     removals 9; checks 24; suffix loads 1; identity 88a29abdba5f94f0",
    "publishing: 2 seeds of 2 restarts; publications 12; fills 19; removals 17; checks 48",
];

/// The shard record's version in `store`.
fn shard_version(store: &Shared) -> Version {
    Client::open(store.clone(), MemLog::default())
        .unwrap()
        .read::<ShardRecord>(Key::Shard(shard()))
        .unwrap()
        .version()
}

/// A step whose shard-record write commits with a lost reply drops the duties' read: with a step due every turn, no
/// step is submitted until the next view of the tenure replaces the read with the record the lost write committed,
/// and the steps after that commit over the new read.
#[test]
fn a_step_with_a_lost_reply_waits_for_the_next_view_before_stepping_again() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let store = Unanswered::over(&stage.store, Arm::Timeout { commit: true });
        let armed = Rc::clone(&store.armed);
        let client = Client::open(store, MemLog::default()).unwrap();
        let mut duties = Duties::new(
            (
                &HostGate::qualified(),
                crate::failover::reconcile::StandbyGate::qualified(),
            ),
            Lane::inline(client, stage.storage),
            records(),
            None,
            wide(),
            super::tests::periods().with_step(NonZeroU64::new(ROUND_US).unwrap()),
        );
        let storage = stage.storage;
        let shared = stage.store.clone();
        let commits = || shared.0.borrow().commit_count(&Key::Shard(shard()));
        let mut churn = Churn::new();
        let (mut fired, mut lost, mut restored, mut waited, mut after) =
            (None, None, None, 0, None);
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let at = duties.step_at;
                let exit = duties.turn(owner, now);
                if duties.open != Open::Opened && lost.is_none() {
                    return exit;
                }
                churn.step(owner, storage, now);
                if commits() >= 5 && fired.is_none() {
                    fired = Some(commits());
                    armed.set(true);
                }
                if let (Some(fired), None, Some(refusal)) = (fired, lost, duties.step_refusal) {
                    assert_eq!(refusal, WriteRefused::Store(StoreError::Unknown));
                    assert_eq!(commits(), fired + 1, "the step's write committed");
                    assert!(duties.read.is_none());
                    lost = Some((commits(), shard_version(&shared)));
                }
                if lost.is_some() && restored.is_none() {
                    match &duties.read {
                        None if now >= at => {
                            waited += 1;
                            assert_eq!(duties.step_at, at, "no step goes out without a read");
                        }
                        None => {}
                        Some(read) => restored = Some(read.version()),
                    }
                }
                if let Some((lost, _)) = lost
                    && restored.is_some()
                    && duties.step_refusal.is_none()
                    && commits() > lost
                {
                    after = Some(commits());
                }
                ended.set(after.is_some());
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let (_, version) = lost.expect("a step's reply was lost");
        assert!(waited >= 1, "a step came due while the duties held no read");
        assert_eq!(
            restored,
            Some(version),
            "the view restored the record the lost write committed"
        );
        assert!(
            after.is_some(),
            "a later step committed over the view's read"
        );
    });
}

/// The test withdraws authority with `Cause::Unheld` when the lane is idle, so any later shard-record commit would
/// come from a step submitted after the withdrawal. The owner stops submitting suffix steps while it keeps polling.
#[test]
fn a_withdrawn_owner_ends_its_suffix_steps() {
    use crate::failover::serving::{Cause, Event};
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = step_duties(&stage, None);
        let storage = stage.storage;
        let shared = stage.store.clone();
        let commits = || shared.0.borrow().commit_count(&Key::Shard(shard()));
        let mut churn = Churn::new();
        let (mut before, mut withdrawn, mut after) = (0u32, None, 0u32);
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let at = duties.step_at;
                let exit = duties.turn(owner, now);
                if duties.open != Open::Opened {
                    return exit;
                }
                let submitted = duties.stepping && duties.step_at != at;
                match withdrawn {
                    None => {
                        churn.step(owner, storage, now);
                        before += u32::from(submitted);
                        if before >= 4 && duties.lane.outstanding() == 0 {
                            owner.authority_event(Event::Withdraw(Cause::Unheld), now);
                            withdrawn = Some((now, commits()));
                        }
                    }
                    Some((at, _)) => {
                        after += u32::from(submitted);
                        ended.set(now >= at + 3 * VIEW_US);
                    }
                }
                exit
            },
        );
        assert!(
            matches!(&served.exit, Exit::Fault(fault) if fault.starts_with(crate::host::serve::TAIL_LEFT)),
            "the withdrawn tenure seals no block, so the stop leaves its pending records: {:?}",
            served.exit
        );
        let (_, at_withdrawal) = withdrawn.expect("steps went out before the withdrawal");
        assert_eq!(after, 0, "steps submitted after the withdrawal");
        assert_eq!(
            commits(),
            at_withdrawal,
            "the shard record's commits after the withdrawal"
        );
    });
}

/// How a step's write withdraws the store client.
#[derive(Clone, Copy)]
enum Withdrawing {
    /// The write commits and the watermark log fails to record the raised mark.
    Unlogged,
    /// A writer outside the host moved the record past the duties' read, and the store applies the step's stale
    /// write two versions past its condition.
    Regressed,
}

/// `Withdrew` records how the serve loop exited, how many turns elapsed between adopting the withdrawing step's
/// completion and exiting, and the authority's withdrawal cause at exit.
struct Withdrew {
    exit: Exit,
    turns_after_adoption: u64,
    cause: Option<crate::failover::serving::Cause>,
}

/// Runs a tenure under mutations and arms `how` on each turn whose sole lane job is a step, until a step write
/// triggers the withdrawal. The inline lane runs the step at its submission, so the shard record's commit count
/// shows whether that step wrote.
fn step_that_withdraws_the_client(how: Withdrawing) -> Withdrew {
    use crate::failover::takeover::tests::rewrite;
    let mut result = None;
    staged_over(warm_volume_certified(0), |mut stage| {
        let store = Unanswered::over(&stage.store, Arm::DoubleWin);
        let armed = Rc::clone(&store.armed);
        let log = MemLog::default();
        let fails = log.fail.clone();
        let client = Client::open(store, log).unwrap();
        let mut duties = Duties::new(
            (
                &HostGate::qualified(),
                crate::failover::reconcile::StandbyGate::qualified(),
            ),
            Lane::inline(client, stage.storage),
            records(),
            None,
            wide(),
            super::tests::periods().with_step(NonZeroU64::new(STEP_US).unwrap()),
        );
        let storage = stage.storage;
        let shared = stage.store.clone();
        let commits = || shared.0.borrow().commit_count(&Key::Shard(shard()));
        let mut churn = Churn::new();
        let (mut steps, mut planted, mut adopted, mut exited) = (0u32, false, None, None);
        let mut turn = 0u64;
        let cause = Cell::new(None);
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                turn += 1;
                let named =
                    (duties.read.as_ref()).is_some_and(|read| read.value().checkpoint.is_some());
                let idle = !duties.writing && !duties.paging && duties.viewing.is_none();
                let covers = !duties.page_next.is_empty()
                    || duties.page_after.is_some()
                    || owner.cover_waits();
                let due = duties.open == Open::Opened
                    && !planted
                    && steps >= 2
                    && named
                    && idle
                    && !covers
                    && now < duties.view_at
                    && (now >= duties.step_at || (duties.suffix_moved(now) && duties.needed()));
                if due {
                    match how {
                        Withdrawing::Unlogged => fails.set(true),
                        Withdrawing::Regressed => {
                            rewrite(&shared, |record| record);
                            armed.set(true);
                        }
                    }
                }
                let (at, before) = (duties.step_at, commits());
                let exit = duties.turn(owner, now);
                let submitted = duties.stepping && duties.step_at != at;
                steps += u32::from(submitted);
                if due {
                    planted = submitted && commits() > before;
                    fails.set(planted && matches!(how, Withdrawing::Unlogged));
                }
                if duties.open == Open::Opened && !planted {
                    churn.step(owner, storage, now);
                }
                let refused = matches!(duties.step_refusal, Some(WriteRefused::Store(_)));
                if planted && refused && adopted.is_none() {
                    adopted = Some(turn);
                }
                if exit.is_some() && exited.is_none() {
                    exited = Some(turn);
                    cause.set(owner.authority_report().withdrawal);
                }
                ended.set(turn >= 20_000);
                exit
            },
        );
        let adopted = adopted.expect("a step's write met the plant and its completion was adopted");
        result = Some(Withdrew {
            exit: served.exit,
            turns_after_adoption: exited.expect("the tenure ended with an exit") - adopted,
            cause: cause.get(),
        });
    });
    result.expect("the tenure ran")
}

#[test]
fn a_step_whose_raised_watermark_the_log_fails_to_record_ends_the_incarnation_at_its_adoption() {
    let left = step_that_withdraws_the_client(Withdrawing::Unlogged);
    assert_eq!(left.exit, Exit::Rerun(Rerun::Withdrawn));
    assert_eq!(
        left.turns_after_adoption, 0,
        "the adopting turn ends the incarnation"
    );
}

#[test]
fn a_step_whose_write_regresses_withdraws_the_tenure_under_regression_at_its_adoption() {
    use crate::failover::serving::Cause;
    let left = step_that_withdraws_the_client(Withdrawing::Regressed);
    assert_eq!(left.exit, Exit::Rerun(Rerun::Withdrawn));
    assert_eq!(left.cause, Some(Cause::Regression));
    assert_eq!(
        left.turns_after_adoption, 0,
        "the adopting turn ends the incarnation"
    );
}

/// What a pass met whose step's completion the lane held from the pass's unit commands on.
#[derive(Debug, Default, PartialEq, Eq)]
struct PassBeside {
    /// The pass proved its stage while the step held the set.
    proved: bool,
    /// The step's answer was unknown.
    unknown: bool,
    /// The pass waited at `Unit::Ended` for the set.
    ended: bool,
    /// The passes published and abandoned, and the slots quarantined, once the set was back.
    after: (u64, u64, usize),
}

/// Runs a capturing tenure whose pass stages three units, and holds the completion of the first suffix step that
/// leaves while the pass has unit commands to stage or to take. The set comes back [`BESIDE_TURNS`] turns later. With `lost` the step's write is
/// not applied and its answer is unknown. With `dropped` a planned exit asks on each of those
/// turns to drop the pass.
fn beside_a_step(lost: bool, dropped: bool) -> PassBeside {
    const BESIDE_TURNS: u32 = 60;
    const BESIDE_UNITS: u32 = 3;
    staged_over(warm_volume_certified(0), |mut stage| {
        let store = Unanswered::over(&stage.store, Arm::Timeout { commit: false });
        let armed = Rc::clone(&store.armed);
        let mut duties = step_duties_on(&stage, store, Some(policy_every(1_000_000)), STEP_US);
        let mut read = PassBeside::default();
        let storage = stage.storage;
        let mut churn = Churn::new();
        let (mut turns, mut away, mut back) = (0_u32, None::<u32>, false);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                turns += 1;
                let writing =
                    |duties: &Duties<'_, _, _, _>| match &duties.capture.as_ref().unwrap().pass {
                        Pass::Writing { unit, .. } => Some(*unit),
                        _ => None,
                    };
                let staging = away.is_none() && writing(&duties).is_some() && !duties.stepping;
                let idle = duties.lane.outstanding() == 0;
                if staging && idle {
                    slot_pass(&mut duties, owner, Some(BESIDE_UNITS), true);
                    duties.lane.inline_mut().hold();
                    armed.set(lost);
                }
                if dropped && away.is_some() {
                    duties.capture.as_mut().unwrap().dropped = true;
                }
                let exit = duties.turn(owner, now);
                if lost && duties.open == Open::Opened && away.is_none() {
                    churn.step(owner, storage, now);
                }
                match away {
                    None if duties.stepping && writing(&duties).is_some() => away = Some(0),
                    None => while duties.lane.inline_mut().release() {},
                    Some(held) if held < BESIDE_TURNS => {
                        assert!(duties.stepping, "premise: the step holds the set");
                        let pass = &duties.capture.as_ref().unwrap().pass;
                        assert!(
                            !matches!(pass, Pass::Publishing { .. } | Pass::Finishing { .. }),
                            "the pass neither publishes nor ends without the set"
                        );
                        read.proved |= matches!(pass, Pass::Proving { .. });
                        let ended = writing(&duties) == Some(Unit::Ended);
                        assert!(ended || !read.ended, "a pass that ends stays at its end");
                        read.ended |= ended;
                        away = Some(held + 1);
                    }
                    Some(_) => {
                        while duties.lane.inline_mut().release() {}
                        back |= !duties.stepping;
                        read.unknown |=
                            duties.step_refusal == Some(WriteRefused::Store(StoreError::Unknown));
                    }
                }
                let capture = duties.capture.as_ref().unwrap();
                let ends = (capture.published, capture.abandoned);
                let over = back && duties.set_here() && ends != (0, 0);
                if over {
                    read.after = (ends.0, ends.1, duties.here().quarantined().len());
                }
                exit.or((over || turns > 4_000).then_some(Exit::Stopped))
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert!(
            back,
            "premise: a step left beside the pass's unit commands: {read:?}"
        );
        read
    })
}

/// The pass writes and reads back its whole stage over what the step left of the set, and its Publish waits for the
/// set. A pass that waits for the set at its unit commands proves nothing in that span.
#[test]
fn a_pass_proves_its_stage_while_a_step_holds_the_set_and_publishes_once_the_set_is_back() {
    let read = beside_a_step(false, false);
    let expected = PassBeside {
        proved: true,
        after: (1, 0, 0),
        ..PassBeside::default()
    };
    assert_eq!(read, expected);
}

#[test]
fn a_step_that_ends_unknown_beside_a_pass_leaves_the_stage_to_the_set_that_returns_and_it_publishes()
 {
    let read = beside_a_step(true, false);
    let expected = PassBeside {
        proved: true,
        unknown: true,
        after: (1, 0, 0),
        ..PassBeside::default()
    };
    assert_eq!(read, expected);
}

#[test]
fn a_pass_dropped_while_a_step_holds_the_set_ends_once_the_set_is_back_and_quarantines_its_slot() {
    let read = beside_a_step(false, true);
    let expected = PassBeside {
        ended: true,
        after: (0, 1, 1),
        ..PassBeside::default()
    };
    assert_eq!(read, expected);
}

/// A tenure that drained its predecessor's commands stages in a quarantined slot until a write of its own strays. The
/// owner reads that mark for a stage whose set a step holds, and a certify leaves nothing to stage over.
#[test]
fn a_stray_beside_a_step_bars_a_stage_in_a_quarantined_slot_and_a_certify_leaves_the_pass_to_wait()
{
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = step_duties(&stage, Some(policy_every(1_000_000)));
        let mut read = None;
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let mut set = PossiblyNamed::new((shard(), 1), layout(), None).drained(true);
                let staged = |set: &mut PossiblyNamed, capture| {
                    let checkpoint = Checkpoint {
                        shard: shard(),
                        session: 1,
                        capture,
                    };
                    StagedCheckpoint::reserved_at(set, checkpoint, 1, vec![Box::new([0; UNIT_LEN])])
                };
                let mut earlier = staged(&mut set, 1);
                earlier.wrote(0);
                earlier.returned();
                earlier.abandon(&mut set);
                assert_eq!(set.quarantined(), [1], "premise");
                let later = staged(&mut set, 2);
                duties.possible = super::Set::Away(Some(UnitTerms::from(&set)));
                let clear = duties.held(owner).admits(&later);
                owner.storage().stray();
                let strayed = duties.held(owner).admits(&later);
                (duties.possible, duties.stepping) = (super::Set::Away(None), true);
                let pass = duties.unit(
                    owner,
                    (2, later),
                    (Unit::Write(0), 0, Behind::None),
                    (now + VIEW_US, false),
                );
                let waits = matches!(
                    pass,
                    Pass::Writing {
                        unit: Unit::Write(0),
                        behind: Behind::None,
                        ..
                    }
                );
                read = Some((clear, strayed, waits));
                Some(Exit::Stopped)
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(
            read,
            Some((true, false, true)),
            "(admitted, admitted behind the stray, the pass keeps its unit beside a certify)"
        );
    });
}

/// With `writing` planted clear while the open's `holder` job, Confirm or Open, holds the set on the lane, a due
/// step waits for the idle lane: it submits nothing and leaves the set with the job.
fn a_step_due_beside_an_outstanding(holder: Open) {
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = step_duties(&stage, None);
        duties.lane.inline_mut().hold();
        let store = stage.store.clone();
        let mut left = None;
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let exit = duties.turn(owner, now);
                if !(duties.open == holder && duties.writing) {
                    duties.lane.inline_mut().release();
                    return exit;
                }
                duties.open = Open::Opened;
                let read = Client::open(store.clone(), MemLog::default())
                    .unwrap()
                    .read::<ShardRecord>(Key::Shard(shard()))
                    .unwrap();
                duties.read = Some(read);
                left = Some(step_beside(&mut duties, owner, now));
                Some(Exit::Stopped)
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(left, Some((false, 1, false)));
    });
}

#[test]
fn a_step_due_beside_an_outstanding_confirm_waits_for_the_idle_lane() {
    a_step_due_beside_an_outstanding(Open::Confirming);
}

#[test]
fn a_step_due_beside_an_outstanding_open_waits_for_the_idle_lane() {
    a_step_due_beside_an_outstanding(Open::Opening);
}

/// Duties with no capture policy cannot publish, so a due publication sets `roll_due`: the tenure's capacity is its
/// bound. The recorded suffix ends seven blocks past its start.
#[test]
fn a_due_publication_with_no_capture_policy_sets_roll_due() {
    let (store, media, _) =
        crate::host::serve::tests::warm_volume_holding((0, 7), false, |replace, _| vec![replace]);
    staged_over((store, media), |mut stage| {
        let mut duties = step_duties_every(&stage, None, ROUND_US);
        let storage = stage.storage;
        let mut churn = Churn::new();
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                assert_eq!(exit, None, "the bound raises no exit");
                if duties.open != Open::Opened {
                    return exit;
                }
                if duties.roll_due() && !ended.get() {
                    let due = duties.suffix_due().expect("a step sampled the signals");
                    assert!(
                        due.publication && !due.handoff,
                        "the due publication set roll_due: {due:?}"
                    );
                    ended.set(true);
                }
                churn.step(owner, storage, now);
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert!(
            !duties.suffix_due().is_some_and(|due| due.handoff),
            "the publication came due before the handoff"
        );
    });
}

/// With a step due on every turn, the pass still takes the set on the turns the steps leave it and publishes: the
/// capture pass runs before the step in a turn.
#[test]
fn a_step_due_every_turn_leaves_the_pass_its_turns_to_publish() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = step_duties_every(&stage, Some(policy_every(1_000_000)), ROUND_US);
        let (mut steps, mut turns) = (0, 0);
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let at = duties.step_at;
                let exit = duties.turn(owner, now);
                turns += 1;
                steps += u32::from(duties.step_at != at);
                ended.set(published(&duties) >= 1 || turns > 3_000);
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert!(steps >= 10, "steps went out: {steps}");
        assert!(published(&duties) >= 1, "a pass published within the turns");
    });
}

/// A proved pass waits for one outstanding step at most. With a step due on every turn, a step goes out on the turn
/// the pass proves. The turn that adopts that step runs the pass before the next step, on an idle lane, so the
/// Publish goes out there, or one turn later when a due view took the lane first: a pass ends at most two turns
/// `Proving`.
#[test]
fn a_proved_pass_publishes_on_the_turn_that_adopts_an_outstanding_step() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = step_duties_every(&stage, Some(policy_every(1_000_000)), ROUND_US);
        let (mut beside, mut run, mut longest, mut turns) = (0u32, 0u32, 0u32, 0u32);
        let mut changed = 0;
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                change_behind(&duties, owner, &mut changed);
                turns += 1;
                let pass = &duties.capture.as_ref().unwrap().pass;
                if matches!(pass, Pass::Proving { .. }) {
                    run += 1;
                    beside += u32::from(duties.stepping);
                    assert!(
                        duties.stepping || duties.viewing.is_some(),
                        "a proved pass waits beside a step or a view"
                    );
                } else {
                    run = 0;
                }
                longest = longest.max(run);
                ended.set(published(&duties) >= 3 || turns > 6_000);
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert!(published(&duties) >= 3, "three passes published");
        assert!(beside >= 1, "a step was outstanding beside a proved pass");
        assert!(
            longest <= 2,
            "a pass ended {longest} turns in a row proving"
        );
    });
}

/// What a planted step refusal left.
struct Refused {
    open: Open,
    refusal: Option<WriteRefused>,
    read: Option<Version>,
    /// The read's version before the plant.
    before: Version,
    /// Steps submitted and passes started after the plant, and whether a later step cleared the refusal.
    steps: u32,
    starts: u32,
    cleared: bool,
}

/// Adopts `refused` as a step's completion on an opened tenure with no job outstanding, then runs four step periods.
fn planted_step_refusal(refused: WriteRefused, policy: Option<CapturePolicy>) -> Refused {
    let mut result = None;
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = step_duties(&stage, policy);
        let mut planted: Option<(u64, Refused)> = None;
        let mut was_idle = true;
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let at = duties.step_at;
                let exit = duties.turn(owner, now);
                let idle = duties
                    .capture
                    .as_ref()
                    .is_none_or(|capture| matches!(capture.pass, Pass::Idle));
                match planted.as_mut() {
                    None => {
                        let ready = duties.open == Open::Opened && !duties.writing && idle;
                        if let Some(read) = duties.read.as_ref().filter(|_| ready) {
                            let before = read.version();
                            let possible = duties.take_set();
                            (duties.writing, duties.stepping) = (true, true);
                            duties.stepped(possible, Err(refused), Some(SuffixDue::default()));
                            let left = Refused {
                                open: duties.open,
                                refusal: duties.step_refusal,
                                read: duties.read.as_ref().map(|read| read.version()),
                                before,
                                steps: 0,
                                starts: 0,
                                cleared: false,
                            };
                            planted = Some((now, left));
                        }
                    }
                    Some((at_plant, left)) => {
                        left.steps += u32::from(duties.step_at != at);
                        left.starts += u32::from(was_idle && !idle);
                        left.cleared |= duties.step_refusal.is_none();
                        ended.set(now > *at_plant + 4 * STEP_US);
                    }
                }
                was_idle = idle;
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        result = planted.map(|(_, left)| left);
    });
    result.expect("the refusal was planted")
}

/// A step refused for a tenure mismatch stops the duties' shard-record writes: no later step goes out and no capture
/// pass starts under a policy that is due.
#[test]
fn a_step_refused_for_its_tenure_stops_the_steps_and_the_passes() {
    let left = planted_step_refusal(WriteRefused::Tenure, Some(policy_every(1_000)));
    assert_eq!(left.open, Open::Stopped);
    assert_eq!(left.refusal, Some(WriteRefused::Tenure));
    assert_eq!((left.steps, left.starts), (0, 0));
}

#[test]
fn a_step_refused_for_its_layout_stops_the_steps_and_the_passes() {
    let left = planted_step_refusal(WriteRefused::Layout, Some(policy_every(1_000)));
    assert_eq!(left.open, Open::Stopped);
    assert_eq!(left.refusal, Some(WriteRefused::Layout));
    assert_eq!(left.read, Some(left.before), "the read is kept");
    assert_eq!((left.steps, left.starts), (0, 0));
}

#[test]
fn a_step_refused_for_its_bounds_stops_the_steps_and_the_passes() {
    use crate::storage::checkpoint::BoundsRefusal;
    let refused = WriteRefused::Bounds(BoundsRefusal::Region {
        step: 23,
        margin: 5,
        region: 22,
    });
    let left = planted_step_refusal(refused, Some(policy_every(1_000)));
    assert_eq!(left.open, Open::Stopped);
    assert_eq!(left.refusal, Some(refused));
    assert_eq!(left.read, Some(left.before), "the read is kept");
    assert_eq!((left.steps, left.starts), (0, 0));
}

/// A step refused before any request for its chain keeps the duties' read, so the next step goes out over it with no
/// view between, and a later step clears the refusal.
#[test]
fn a_step_refused_for_its_chain_keeps_the_read_and_steps_again() {
    let left = planted_step_refusal(WriteRefused::Chain, None);
    assert_eq!(left.open, Open::Opened);
    assert_eq!(left.refusal, Some(WriteRefused::Chain));
    assert_eq!(left.read, Some(left.before), "the read is kept");
    assert!(left.steps >= 1);
    assert!(left.cleared, "a later step cleared the refusal");
}

/// What a Publish over a named checkpoint with a lost reply left: its slot, the slot the record names once the
/// Confirm settled the set, the set's slots then, the capacity the log admits at the refusal and at the end,
/// whether a later pass started, and the abandoned count at the end, which read 1 at the refusal.
struct Lost {
    slot: u32,
    named: Option<u32>,
    settled: Vec<u32>,
    capacity: (u64, u64),
    restarted: bool,
    abandoned: u64,
}

/// Runs a tenure whose due publication starts a pass under a policy that is never due and loses the reply of that
/// pass's Publish, whose write commits when `commit`; then serves 300 turns past the settling Confirm.
fn lost_publish(commit: bool) -> Lost {
    let mut result = None;
    staged_over(warm_volume_certified(0), |mut stage| {
        stage.rounds.write_once(&layout());
        let store = Unanswered::over(&stage.store, Arm::Timeout { commit });
        let armed = Rc::clone(&store.armed);
        let client = Client::open(store, MemLog::default()).unwrap();
        let mut duties = Duties::new(
            (
                &HostGate::qualified(),
                crate::failover::reconcile::StandbyGate::qualified(),
            ),
            Lane::inline(client, stage.storage),
            records(),
            None,
            wide(),
            super::tests::periods().with_step(NonZeroU64::new(STEP_US).unwrap()),
        )
        .capturing(policy_every(NEVER), EngineBudget::unlimited())
        .unwrap();
        duties.margin_only = true;
        let storage = stage.storage;
        let shared = stage.store.clone();
        let mut churn = Churn::new();
        let commits = || shared.0.borrow().commit_count(&Key::Shard(shard()));
        let (mut slot, mut refused, mut confirmed, mut settled) = (None, None, false, None);
        let (mut turns, mut restarted) = (0, false);
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                if duties.open != Open::Opened {
                    return exit;
                }
                churn.step(owner, storage, now);
                let capture = duties.capture.as_ref().unwrap();
                let idle = matches!(capture.pass, Pass::Idle);
                let capacity = storage.with_suffix(|log| log.capacity()).unwrap();
                match (slot, refused, settled.as_ref()) {
                    (None, ..) => {
                        if let Pass::Proving { staged, .. } = &capture.pass {
                            slot = Some(staged.slot());
                            armed.set(true);
                        }
                    }
                    (Some(slot), None, _) => {
                        if capture.refusal.is_some() {
                            assert_eq!(
                                capture.refusal,
                                Some(WriteRefused::Store(StoreError::Unknown))
                            );
                            assert_eq!(duties.settling, Some(slot));
                            assert!(duties.read.is_none(), "no step can raise the capacity");
                            assert_eq!(capture.abandoned, 1, "the refused Publish counts");
                            refused = Some((commits(), capacity));
                        }
                    }
                    (Some(slot), Some((at_refusal, before)), None) => {
                        assert!(
                            matches!(capture.pass, Pass::Idle | Pass::Finishing { .. }),
                            "no pass starts before the Confirm settles the set"
                        );
                        if duties.settling.is_some() && duties.writing {
                            // The inline lane ran the settling Confirm at its submission.
                            assert_eq!(commits(), at_refusal + 1, "the settling Confirm committed");
                            confirmed = true;
                        }
                        if duties.settling.is_none() && !duties.writing {
                            assert!(confirmed, "an acknowledged Confirm settled the set");
                            let named = shard_record(&shared).checkpoint.map(|named| named.slot);
                            settled = Some((slot, named, duties.here().slots(), before));
                        }
                    }
                    (Some(_), Some(_), Some(_)) => {
                        turns += 1;
                        restarted |= !idle;
                        ended.set(restarted || turns >= 300);
                    }
                }
                if ended.get() {
                    let (slot, named, set, at_refusal) = settled.clone().unwrap();
                    result = Some(Lost {
                        slot,
                        named,
                        settled: set,
                        capacity: (at_refusal, capacity),
                        restarted,
                        abandoned: capture.abandoned,
                    });
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
    });
    result.expect("the Confirm settled the set")
}

/// PossNamedCoversStore: a Publish over a named checkpoint whose write commits with a lost reply holds the next
/// capture start until a Confirm over the next view's read settles the set to the published checkpoint. The
/// publication it served is no longer due: the log's capacity rises over the settled floor and no second pass
/// starts.
#[test]
fn a_warm_publish_that_commits_with_a_lost_reply_settles_the_set_before_another_pass() {
    let lost = lost_publish(true);
    assert_eq!(lost.named, Some(lost.slot), "the Publish committed");
    assert_eq!(lost.settled, [lost.slot], "the Confirm settled the set");
    assert!(!lost.restarted, "no second pass started");
    assert_eq!(
        lost.abandoned, 1,
        "the count of abandoned passes keeps the Publish whose reply was lost"
    );
    assert!(
        lost.capacity.1 > lost.capacity.0,
        "a step raised the capacity over the settled floor: {:?}",
        lost.capacity
    );
}

/// A Publish over a named checkpoint whose write did not commit, with a lost reply, leaves its publication due once
/// the Confirm settled the set, so a later pass starts.
#[test]
fn a_warm_publish_lost_before_its_commit_starts_another_pass_once_the_set_settled() {
    let lost = lost_publish(false);
    assert_ne!(lost.named, Some(lost.slot), "the Publish did not commit");
    assert!(!lost.settled.contains(&lost.slot));
    assert!(lost.restarted, "the publication still due started a pass");
}

/// A removal behind the tenure's first Publish starts a second pass at the next time ceiling. When the second
/// Publish times out before commit, the first checkpoint's cut still precedes the removal's log record, so the
/// following ceiling starts a third pass with the membership unchanged, and that pass publishes. Each of the three
/// passes starts after a view submitted after its due turn completes. The third checkpoint holds no row of the removed
/// object, and a start over it serves the other three and misses that one: its cut lies past the removal's record, so
/// no replay would take the row out.
#[test]
fn a_pass_whose_publish_is_lost_leaves_its_change_to_the_next_ceiling_s_pass() {
    let volume = staged_over(warm_volume_certified(0), |mut stage| {
        let store = Unanswered::over(&stage.store, Arm::Timeout { commit: false });
        let armed = Rc::clone(&store.armed);
        let policy = Some(policy_every(CEILING_US * 1_000));
        let mut duties = step_duties_on(&stage, store, policy, STEP_US);
        let (storage, shared) = (stage.storage, stage.store.clone());
        let (mut starts, mut running, mut changed) = (Vec::new(), false, false);
        let (mut due_views, mut behind) = (None, Vec::new());
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let resting = matches!(duties.capture.as_ref().unwrap().pass, Pass::Idle);
                let due = resting && duties.capture_due(now) == Some(true);
                let exit = duties.turn(owner, now);
                if duties.open != Open::Opened {
                    return exit;
                }
                tick_fills(storage, now);
                if due && due_views.is_none() {
                    due_views = Some(duties.views);
                }
                let viewed = duties.views - u64::from(duties.viewing.is_some());
                let capture = duties.capture.as_ref().unwrap();
                let idle = matches!(capture.pass, Pass::Idle);
                if !idle && !running {
                    starts.push(now);
                    behind.push((due_views.take(), viewed));
                }
                running = !idle;
                if capture.published == 1 && idle && !changed {
                    let mut budget = WorkBudget::new(1 << 20);
                    let invalidated = owner.invalidate(&object_key(4), 4, &mut budget);
                    let removed = invalidated.map(|invalidation| invalidation.removed.is_some());
                    assert_eq!(removed, Ok(true), "object 4 is resident");
                    changed = true;
                }
                if starts.len() == 2 && matches!(capture.pass, Pass::Proving { .. }) {
                    armed.set(true);
                }
                let last = starts.last().copied().unwrap_or(now);
                ended.set(capture.published == 2 && idle || now >= last + 4 * CEILING_US);
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let capture = duties.capture.as_ref().unwrap();
        assert_eq!(
            (starts.len(), capture.published, capture.abandoned),
            (3, 2, 1),
            "the second pass ends abandoned and a third publishes: {starts:?}"
        );
        let ceiling = starts[1] + CEILING_US;
        assert!(
            (ceiling..=ceiling + VIEW_US).contains(&starts[2]),
            "the third pass starts one ceiling behind the second's start: {starts:?}"
        );
        let early: Vec<(usize, u64, u64)> = (behind.iter().enumerate())
            .filter_map(|(pass, (looked, viewed))| {
                let looked = looked.expect("a due turn ahead of each start");
                (*viewed <= looked).then_some((pass, looked, *viewed))
            })
            .collect();
        assert!(
            early.is_empty(),
            "a view submitted behind each pass's due turn completed ahead of its start; each pass that started \
             earlier, with the views submitted at its due turn and those completed at its start: {early:?}"
        );
        assert!(
            cut_covers_the_log(&shared, storage),
            "the third pass's cut covers the removal's record"
        );
        let named = shard_record(&shared)
            .checkpoint
            .expect("a named checkpoint");
        let rows = checkpoint_entries(storage, &stage.media, (shard(), named));
        let held = |n: &u8| rows.iter().any(|row| row.key == object_key(*n));
        assert_eq!(
            (KEYS.filter(held).collect::<Vec<_>>(), rows.len()),
            (vec![1, 2, 3], 3),
            "the third checkpoint holds the warm objects but the removed one"
        );
        (shared, stage.media.clone())
    });
    let mut held = warm_objects();
    held.remove(&4);
    let next = crate::host::serve::tests::inline(|| {
        cycle(
            volume,
            &mut held,
            &mut Choices::of(1),
            &mut Reached::default(),
        )
        .map(drop)
    });
    assert_eq!(
        next,
        Ok(()),
        "the next start serves what the third checkpoint holds"
    );
}

#[test]
fn a_start_behind_a_pass_that_began_inside_a_wait_waits_for_a_view_of_its_own() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let store = Unanswered::over(&stage.store, Arm::Timeout { commit: true });
        let armed = Rc::clone(&store.armed);
        let policy = Some(policy_every(CEILING_US * 1_000));
        let mut duties = step_duties_on(&stage, store, policy, STEP_US);
        let storage = stage.storage;
        let (mut starts, mut running, mut changed) = (Vec::new(), false, 0_u8);
        let (mut due_views, mut behind, mut owed) = (None, Vec::new(), false);
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let resting = matches!(duties.capture.as_ref().unwrap().pass, Pass::Idle);
                let due = resting && duties.capture_due(now) == Some(true);
                if starts.len() == 1 && due_views.is_some() && !owed {
                    duties.owe_publication();
                    owed = true;
                }
                let exit = duties.turn(owner, now);
                if duties.open != Open::Opened {
                    return exit;
                }
                tick_fills(storage, now);
                if due && due_views.is_none() {
                    due_views = Some(duties.views);
                }
                let viewed = duties.views - u64::from(duties.viewing.is_some());
                let capture = duties.capture.as_ref().unwrap();
                let idle = matches!(capture.pass, Pass::Idle);
                if !idle && !running {
                    starts.push(now);
                    behind.push((due_views.take(), viewed));
                }
                running = !idle;
                let settled = duties.settling.is_none() && !duties.writing;
                if idle && settled && capture.published == u64::from(changed) + 1 && changed < 2 {
                    let mut budget = WorkBudget::new(1 << 20);
                    let invalidated = owner.invalidate(&object_key(4 - changed), 4, &mut budget);
                    let removed = invalidated.map(|invalidation| invalidation.removed.is_some());
                    assert_eq!(removed, Ok(true), "the warm object is resident");
                    changed += 1;
                }
                if starts.len() == 2 && matches!(capture.pass, Pass::Proving { .. }) {
                    armed.set(true);
                }
                let last = starts.last().copied().unwrap_or(now);
                ended.set(starts.len() == 3 || now >= last + 4 * CEILING_US);
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let capture = duties.capture.as_ref().unwrap();
        assert_eq!(
            (owed, starts.len(), capture.published, capture.abandoned),
            (true, 3, 2, 1),
            "premise: the second pass starts for the publication owed inside its wait, loses its Publish's \
             reply behind the commit, and a third starts: {starts:?}"
        );
        let waited = |(looked, viewed): (Option<u64>, u64)| {
            let looked = looked.expect("a due turn ahead of the start");
            (viewed > looked, looked, viewed)
        };
        assert!(
            !waited(behind[1]).0,
            "premise: the second pass starts inside the wait that its due turn began: {behind:?}"
        );
        let (behind_view, looked, viewed) = waited(behind[2]);
        assert!(
            behind_view,
            "a view submitted behind the third pass's due turn completed ahead of its start: {viewed} views \
             completed at the start, {looked} submitted at the due turn"
        );
    });
}

/// Adopts an acknowledged Confirm of a tenure whose open runs again after a refused suffix reservation, while a
/// Publish of that tenure with an unknown outcome is unsettled, its publication due and both bits of the last suffix
/// step's signal set. With `committed` the read the Confirm wrote names the checkpoint that Publish submitted;
/// otherwise it names the checkpoint of that Publish's base. Returns whether the publication is due, the open
/// afterwards, whether the Confirm left no Publish unsettled, the publications the capture counted, the last suffix
/// step's signal and the `publication_due` of [`Duties::observed`].
fn reopening_confirm(committed: bool) -> (bool, Open, bool, u64, Option<SuffixDue>, Option<bool>) {
    let mut result = None;
    staged_over(warm_volume_certified(0), |stage| {
        let mut duties = step_duties(&stage, Some(policy_every(NEVER)));
        let mut client = Client::open(stage.store.clone(), MemLog::default()).unwrap();
        let read = client.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        let named = read
            .value()
            .checkpoint
            .expect("the warm record names a checkpoint");
        let other = NamedCheckpoint {
            slot: named.slot + 1,
            capture: named.capture + 1,
            ..named
        };
        let (prior, submitted) = match committed {
            true => (Some(other), named),
            false => (Some(named), other),
        };
        duties.open = Open::Confirming;
        duties.unsettled = Some(super::Unsettled {
            prior,
            submitted: vec![submitted],
        });
        duties.capture.as_mut().unwrap().publish_due = true;
        duties.due = Some(SuffixDue {
            handoff: true,
            publication: true,
        });
        duties.settle((Ok((read, false)), false), Open::Opening, 0);
        let capture = duties.capture.as_ref().unwrap();
        let (due, published) = (capture.publish_due, capture.published);
        let settled = duties.unsettled.is_none();
        let (signal, observed) = (duties.suffix_due(), duties.observed().publication_due);
        result = Some((due, duties.open, settled, published, signal, observed));
    });
    result.expect("the stage ran")
}

/// A reopening Confirm whose read names the checkpoint an unsettled Publish submitted shows that Publish committed:
/// the publication it served is no longer due and is counted once, and the acknowledged Confirm clears the
/// unsettled Publish. The settlement clears the publication bit of the last step's signal with the capture's flag
/// and leaves the handoff bit as sampled, so the observation reads no publication owed.
#[test]
fn a_reopening_confirm_over_a_committed_lost_publish_clears_the_due_publication() {
    let signal = SuffixDue {
        handoff: true,
        publication: false,
    };
    assert_eq!(
        reopening_confirm(true),
        (false, Open::Opening, true, 1, Some(signal), Some(false))
    );
}

/// A reopening Confirm whose read names the unsettled Publish's base checkpoint leaves the publication due and
/// counts none, and the acknowledged Confirm clears the unsettled Publish. The last step's signal stays as sampled,
/// and the observation reads the publication owed.
#[test]
fn a_reopening_confirm_over_the_base_checkpoint_keeps_the_publication_due() {
    let signal = SuffixDue {
        handoff: true,
        publication: true,
    };
    assert_eq!(
        reopening_confirm(false),
        (true, Open::Opening, true, 0, Some(signal), Some(true))
    );
}

/// What a planted settling Confirm refusal left: the open and the settling slot on the turn of the plant, whether
/// the read was dropped, the steps submitted and passes started while the set stayed unsettled, and whether a later
/// Confirm settled it.
struct Unsettled {
    open: Open,
    settling: Option<u32>,
    dropped: bool,
    steps: u32,
    starts: u32,
    settled: bool,
}

/// Adopts `refused` as the completion of a settling Confirm on an opened tenure with no job outstanding, under a
/// policy that is always due, then runs three view periods.
fn planted_settling_refusal(refused: WriteRefused) -> Unsettled {
    let mut result = None;
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = step_duties(&stage, Some(policy_every(1_000)));
        let mut planted: Option<(u64, Unsettled)> = None;
        let mut was_idle = true;
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let at = duties.step_at;
                let exit = duties.turn(owner, now);
                let idle = idle(&duties);
                match planted.as_mut() {
                    None => {
                        if duties.open == Open::Opened
                            && !duties.writing
                            && idle
                            && duties.read.is_some()
                        {
                            // A slot the record never names, as a lost Publish's that did not commit.
                            duties.settling = Some(u32::MAX);
                            let possible = duties.take_set();
                            duties.read = None;
                            duties.writing = true;
                            duties.resettled(possible, Err(refused));
                            let left = Unsettled {
                                open: duties.open,
                                settling: duties.settling,
                                dropped: duties.read.is_none(),
                                steps: 0,
                                starts: 0,
                                settled: false,
                            };
                            planted = Some((now, left));
                        }
                    }
                    Some((at_plant, left)) => {
                        if duties.settling.is_some() {
                            left.steps += u32::from(duties.step_at != at);
                            left.starts += u32::from(was_idle && !idle);
                        } else {
                            left.settled = true;
                        }
                        ended.set(now > *at_plant + 3 * VIEW_US);
                    }
                }
                was_idle = idle;
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        result = planted.map(|(_, left)| left);
    });
    result.expect("the refusal was planted")
}

/// A settling Confirm that ends with a store error keeps the set unsettled and drops the read: no step goes out and
/// no pass starts until a Confirm over a later view's read commits.
#[test]
fn a_settling_confirm_with_a_store_error_confirms_again_before_any_step_or_pass() {
    let left = planted_settling_refusal(WriteRefused::Store(StoreError::Unknown));
    assert_eq!(left.open, Open::Opened);
    assert_eq!(left.settling, Some(u32::MAX));
    assert!(left.dropped, "the read is dropped");
    assert_eq!((left.steps, left.starts), (0, 0));
    assert!(left.settled, "a later Confirm settled the set");
}

/// A settling Confirm refused for a tenure mismatch stops the duties' shard-record writes: no step goes out, no pass
/// starts and no later Confirm settles the set.
#[test]
fn a_settling_confirm_refused_for_its_tenure_stops_the_writes() {
    let left = planted_settling_refusal(WriteRefused::Tenure);
    assert_eq!(left.open, Open::Stopped);
    assert_eq!((left.steps, left.starts), (0, 0));
    assert!(!left.settled);
}

/// A tenure whose record names no checkpoint submits no suffix step, with a step due every turn, until its first
/// Publish reopens it over the published checkpoint; steps go out after that.
#[test]
fn steps_wait_for_a_record_that_names_a_checkpoint() {
    let store = super::capture_tests::fresh_store();
    staged_fresh(store, |mut stage| {
        let mut duties = step_duties_every(&stage, Some(policy_every(5_000_000)), ROUND_US);
        let (mut eligible, mut early, mut later, mut turns) = (0, 0, 0, 0);
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let (at, opened) = (duties.step_at, duties.open == Open::Opened);
                let unnamed =
                    (duties.read.as_ref()).is_some_and(|read| read.value().checkpoint.is_none());
                let ready = opened && !duties.writing && duties.set_here();
                let exit = duties.turn(owner, now);
                turns += 1;
                let stepped = u32::from(duties.step_at != at);
                if published(&duties) == 0 {
                    eligible += u32::from(ready && unnamed && now >= at);
                    early += stepped;
                } else if duties.open == Open::Opened {
                    later += stepped;
                }
                ended.set(later >= 3 || turns > 5_000);
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert!(
            eligible >= 1,
            "a step came due over a record naming no checkpoint"
        );
        assert_eq!(early, 0, "no step before the first Publish");
        assert!(later >= 3, "steps went out after the reopen: {later}");
    });
}

/// PossNamedCoversStore: the encode carries the stage's slot reservation and leaves the set on the owner thread, so
/// suffix steps go out while the helpers hold the encode's terminal. A terminal that lands while the lane holds a
/// step's completion waits: the pass stays in its encode until the set returned, then stages its units and
/// publishes.
#[test]
fn steps_go_out_while_the_helpers_encode_and_the_terminal_waits_for_the_set() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = step_duties(&stage, Some(policy_every(1_000_000)));
        crate::storage::PARK_RECOVERY.with(|park| park.set(true));
        let (mut steps, mut landed, mut waited) = (0u32, false, 0u32);
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let at = duties.step_at;
                let exit = duties.turn(owner, now);
                let encoding =
                    matches!(duties.capture.as_ref().unwrap().pass, Pass::Encoding { .. });
                let submitted = duties.stepping && duties.step_at != at;
                if encoding && !landed {
                    steps += u32::from(submitted);
                    if steps == 2 {
                        // Later completions stay on the lane, the next step's among them.
                        duties.lane.inline_mut().hold();
                    }
                    if steps >= 3 && submitted {
                        owner.release_parked();
                        landed = true;
                    }
                } else if landed && waited < 20 {
                    assert!(duties.stepping, "the lane holds the step's completion");
                    assert!(
                        encoding,
                        "the encode's terminal waits while a step holds the set"
                    );
                    waited += 1;
                } else if landed {
                    while duties.lane.inline_mut().release() {}
                }
                ended.set(published(&duties) == 1);
                exit
            },
        );
        crate::storage::PARK_RECOVERY.with(|park| park.set(false));
        assert_eq!(served.exit, Exit::Stopped);
        assert!(steps >= 3, "steps went out during the encode: {steps}");
        assert_eq!(waited, 20);
        let capture = duties.capture.as_ref().unwrap();
        assert_eq!((capture.refused, capture.abandoned), (0, 0));
    });
}

/// A panicked encode ends the tenure on the turn that takes its terminal, and that turn submits no lane job: with a
/// suffix step due, the set on the owner thread and the lane idle, the turn returns `Rerun(Unwound)` and leaves the
/// step unsubmitted, so the exit starts no store write.
#[test]
fn a_turn_that_ends_on_a_panicked_encode_submits_no_step() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = step_duties(&stage, Some(policy_every(1_000_000)));
        crate::storage::PARK_RECOVERY.with(|park| park.set(true));
        crate::storage::ENCODE_PANIC.with(|panic| panic.set(true));
        let mut ended = None;
        let (served, _) = stage.serve_until(
            |_, turn, stop| {
                if turn >= 20_000 {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let encoding = (duties.capture.as_ref())
                    .is_some_and(|capture| matches!(capture.pass, Pass::Encoding { .. }));
                let named =
                    (duties.read.as_ref()).is_some_and(|read| read.value().checkpoint.is_some());
                // The turn adopts nothing and submits no view, so only the step can take the lane.
                let due = encoding
                    && named
                    && duties.open == Open::Opened
                    && duties.set_here()
                    && duties.lane.outstanding() == 0
                    && now >= duties.step_at
                    && now < duties.view_at;
                if due {
                    owner.release_parked();
                }
                let at = duties.step_at;
                let exit = duties.turn(owner, now);
                if due {
                    let submitted = duties.stepping || duties.step_at != at;
                    ended = Some((exit.clone(), submitted, duties.lane.outstanding()));
                }
                exit
            },
        );
        crate::storage::ENCODE_PANIC.with(|panic| panic.set(false));
        crate::storage::PARK_RECOVERY.with(|park| park.set(false));
        assert_eq!(served.exit, Exit::Rerun(Rerun::Unwound));
        assert_eq!(
            ended,
            Some((Some(Exit::Rerun(Rerun::Unwound)), false, 0)),
            "the turn that took the panicked terminal submitted a step"
        );
    });
}

thread_local! {
    /// The planted control of a step that sampled no signal: the duties store a default signal for it.
    pub(super) static DEFAULT_SIGNAL: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn default_signal() -> bool {
    DEFAULT_SIGNAL.with(Cell::get)
}

thread_local! {
    pub(super) static CYCLE_PERIOD_ONLY: Cell<bool> = const { Cell::new(false) };
    /// A `Some` value overrides the cycle's suffix flush interval in nanoseconds.
    pub(super) static CYCLE_FLUSH_NS: Cell<Option<u64>> = const { Cell::new(None) };
    /// `CYCLE_RESTING` counts successful `plant` calls whose subsequent suffix check reports a non-idle log.
    pub(super) static CYCLE_RESTING: Cell<u32> = const { Cell::new(0) };
}

/// Drives [`Duties::stepped`] with a committed read and no signal, the completion of a step whose sample's one try
/// of the capture mutex failed, over duties whose last step sampled a due handoff and a due publication: once with
/// `roll_due` and the capture's `publish_due` clear and once with both set. Returns the first mismatch with: the
/// read adopted, the set back on the owner thread, both flags as they were, no signal stored, and a report entry
/// over [`Duties::observed`] whose `publication_due` reads unavailable while the capture holds no publication due
/// and true while it holds one.
fn step_without_a_signal() -> Result<(), String> {
    let mut result = None;
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = step_duties(&stage, Some(policy_every(NEVER)));
        let store = stage.store.clone();
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let exit = duties.turn(owner, now);
                let ready = duties.open == Open::Opened
                    && duties.set_here()
                    && duties.lane.outstanding() == 0
                    && duties.read.is_some()
                    && idle(&duties);
                if !ready {
                    return exit;
                }
                result = Some([false, true].into_iter().try_for_each(|flags| {
                    let read = Client::open(store.clone(), MemLog::default())
                        .unwrap()
                        .read::<ShardRecord>(Key::Shard(shard()))
                        .unwrap();
                    let version = read.version();
                    duties.read = None;
                    duties.due = Some(SuffixDue {
                        handoff: true,
                        publication: true,
                    });
                    duties.roll_due = flags;
                    duties.capture.as_mut().unwrap().publish_due = flags;
                    let possible = duties.take_set();
                    (duties.writing, duties.stepping) = (true, true);
                    duties.stepped(possible, Ok(read), None);
                    let entry = owner.report_entry(now, &duties.observed());
                    let adopted = duties.read.as_ref().map(|read| read.version());
                    let returned = (duties.set_here(), duties.writing, duties.stepping);
                    let publish_due = duties.capture.as_ref().unwrap().publish_due;
                    let checks = [
                        ("the read", adopted == Some(version), format!("{adopted:?}")),
                        (
                            "the set, writing, stepping",
                            returned == (true, false, false),
                            format!("{returned:?}"),
                        ),
                        (
                            "roll_due",
                            duties.roll_due() == flags,
                            format!("{}", duties.roll_due()),
                        ),
                        (
                            "publish_due",
                            publish_due == flags,
                            format!("{publish_due}"),
                        ),
                        (
                            "the stored signal",
                            duties.suffix_due().is_none(),
                            format!("{:?}", duties.suffix_due()),
                        ),
                        (
                            "the entry's publication_due",
                            entry.as_ref().map(|entry| entry.publication_due)
                                == Some(flags.then_some(true)),
                            format!("{:?}", entry.map(|entry| entry.publication_due)),
                        ),
                    ];
                    (checks.into_iter()).try_for_each(|(field, held, left)| match held {
                        true => Ok(()),
                        false => Err(format!("{field}: {left} with the flags {flags}")),
                    })
                }));
                Some(Exit::Stopped)
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
    });
    result.expect("the tenure opened")
}

fn floor_zero_log(
    write: crate::storage::device::BlockWrite,
    end: u64,
) -> (Storage<TestPlatform>, Shared, u64) {
    use crate::failover::restart::tests as restart_tests;
    let session = crate::storage::session_at(3, 3).get();
    let mine = Suffix {
        session,
        start: 4,
        certified: 4,
        end,
    };
    let earlier = Suffix {
        session: session - 2,
        start: 0,
        certified: 4,
        end: 4,
    };
    let named = NamedCheckpoint {
        slot: 0,
        session,
        capture: 0,
        units: 1,
    };
    let storage = crate::storage::warm_sim::storage(1);
    storage.set_attached_pair((shard(), session)).unwrap();
    // The storage stands in for an attach that bound the layout the log opens over and each step's set names.
    storage.set_attached_layout(layout()).unwrap();
    storage.set_block_write(write).unwrap();
    let store = restart_tests::store(
        ShardRecord {
            checkpoint: Some(named),
            ancestry: Ancestry::new(&[earlier, mine]).unwrap(),
            ..restart_tests::shard_record(4)
        },
        restart_tests::volume_record(),
    );
    let opened = storage.with_suffix(|log| {
        log.seals(write);
        let open = (bounds().limits, &layout());
        log.open((crate::storage::Crc32c::detect(), shard()), open, mine, 0)
    });
    assert_eq!(opened, Ok(true), "premise: the log opens at floor 0");
    (storage, store, session)
}

#[test]
fn a_step_over_a_read_the_set_does_not_hold_returns_no_signal_and_sets_no_latch() {
    use crate::failover::records::Host;
    use crate::failover::retire::Target;
    use crate::host::lane::{Done, Job};
    use crate::storage::device::BlockWrite;
    assert!(!default_signal(), "premise: no default signal stands in");
    let key = Key::Shard(shard());
    let both = Some(SuffixDue {
        handoff: true,
        publication: true,
    });
    let wide = SuffixBounds {
        step: 22,
        margin: 21,
        ..bounds()
    };
    let arms = [BlockWrite::Atomic, BlockWrite::Sealed]
        .into_iter()
        .flat_map(|write| [(write, 22), (write, 9)]);
    for (write, end) in arms {
        let arm = format!("{write:?}, the reserved end {end}");
        let (storage, store, session) = floor_zero_log(write, end);
        let landed = storage.probe_widest(0);
        assert!(matches!(landed, Some(Ok(_))), "{arm}: {landed:?}");
        let client = Client::open(store.clone(), MemLog::default()).unwrap();
        let gates = (
            &HostGate::qualified(),
            crate::failover::reconcile::StandbyGate::qualified(),
        );
        let lane = Lane::inline(client, &storage);
        let duties = Duties::new(gates, lane, records(), None, wide, super::tests::periods());
        let mut duties = duties
            .capturing(policy_every(NEVER), EngineBudget::unlimited())
            .unwrap();
        let read = Client::open(store.clone(), MemLog::default())
            .unwrap()
            .read::<ShardRecord>(key)
            .unwrap();
        assert_eq!(
            (read.value().cut, read.value().ancestry.as_slice()[0].start),
            (0, 0),
            "{arm}: premise: the read's floor is 0"
        );
        let own = Target::of(read.value());
        let other = Target {
            owner: Host::new(own.owner.get() + 1).unwrap(),
            ..own
        };
        let log = || {
            storage
                .with_suffix(|log| {
                    let due = (log.handoff_due(21), log.publication_due(21));
                    (due, log.capacity(), log.recorded())
                })
                .unwrap()
        };
        let requests = || store.0.borrow().requests(&key);
        let latches = |duties: &CaptureDuties<'_>| {
            let publish_due = duties.capture.as_ref().unwrap().publish_due;
            (
                duties.roll_due(),
                publish_due,
                duties.suffix_due(),
                duties.sampled,
            )
        };
        let step = |duties: &mut CaptureDuties<'_>, own: Target| {
            let possible = match duties.set_here() {
                true => duties.take_set(),
                false => PossiblyNamed::new((shard(), session), layout(), read.value().checkpoint),
            };
            (duties.writing, duties.stepping) = (true, true);
            let job = Job::Step {
                possible,
                read: read.clone(),
                own,
                bounds: wide,
                holds: (1_000, 1_000),
            };
            assert!(duties.lane.submit(job).is_ok(), "the lane is idle");
            let Some(Done::Step {
                possible,
                stepped,
                due,
                ..
            }) = duties.lane.poll()
            else {
                panic!("the step completes")
            };
            let result = stepped.as_ref().map(|read| read.version()).map_err(|e| *e);
            duties.stepped(possible, stepped, due);
            (result, due)
        };
        let (before, sent) = (log(), requests());
        assert_eq!(
            before.0,
            (true, end == 22),
            "{arm}: premise: the signals due"
        );
        let unheld = step(&mut duties, other);
        let expected = match end {
            22 => Ok(read.version()),
            _ => Err(WriteRefused::Tenure),
        };
        assert_eq!(
            (unheld, latches(&duties)),
            ((expected, None), (false, false, None, false)),
            "{arm}: the unheld step returns no signal and sets no latch"
        );
        assert_eq!((log(), requests()), (before, sent), "{arm}: no change");
        if end != 22 {
            assert_eq!(duties.open, Open::Stopped, "{arm}: the refusal stops");
            continue;
        }
        let held = step(&mut duties, own);
        assert_eq!(
            (held, latches(&duties)),
            ((Ok(read.version()), both), (true, true, both, true)),
            "{arm}: the held step's signals latch"
        );
        let unsampled = storage.with_suffix(|_| step(&mut duties, own)).unwrap();
        assert_eq!(
            (unsampled, latches(&duties)),
            ((Ok(read.version()), None), (true, true, None, true)),
            "{arm}: a step that sampled nothing clears no latch"
        );
        assert_eq!((log(), requests()), (before, sent), "{arm}: no change");
    }
}

/// A step that sampled no signal, as `suffix_step` returns when its sample's one try of the capture mutex fails,
/// still returns its read and the set, and reports its signal as unavailable: `roll_due` and the capture's `publish_due`
/// keep their values and [`Duties::suffix_due`] reads `None`. The report entry's `publication_due` then reads the
/// capture's flag alone: unavailable while the capture holds no publication due, true while it holds one.
#[test]
fn a_step_that_sampled_no_signal_adopts_its_read_and_reads_its_signal_unavailable() {
    step_without_a_signal().unwrap_or_else(|failure| panic!("{failure}"));
}

/// Control for the absent signal, planted: duties that store a default signal for a step that sampled none read a
/// known signal with neither a handoff nor a publication due, and the check fails on the stored signal.
#[test]
fn duties_that_store_a_default_signal_for_a_step_that_sampled_none_fail_the_check() {
    DEFAULT_SIGNAL.with(|plant| plant.set(true));
    let failed = step_without_a_signal();
    DEFAULT_SIGNAL.with(|plant| plant.set(false));
    let failure = failed.expect_err("the check fails");
    assert_eq!(
        failure,
        "the stored signal: Some(SuffixDue { handoff: false, publication: false }) with the flags false"
    );
}

/// The owner adopts a store job's counts of lost tries with the job's completion, and its report holds their sum.
/// The case holds the capture mutex across three turns that submit a job: the turn of the tenure's first Open,
/// which loses its placement, and the turns of the next two Steps behind the settled open, each of which loses its
/// sample. The inline lane runs a job inside its submit and lands the completion for the next turn, so the report
/// changes on the turn behind each held submission and on no other: by the placement, by one sample, by the second
/// sample. The Open's repeat, the Step that the turn of the settled open submits and the Steps behind the last
/// held one run with the mutex free and add nothing.
#[test]
fn the_owner_s_report_holds_the_lost_tries_of_each_open_and_step_it_adopted() {
    // The turns whose submission ran under the held mutex, and each turn at which the report's counts changed.
    let (mut held, mut changed) = (Vec::new(), Vec::new());
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = step_duties(&stage, Some(policy_every(NEVER)));
        let storage = stage.storage;
        let (mut turn, mut free_behind) = (0_u32, 0_u32);
        let mut last = LostTries::default();
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                turn += 1;
                // The inline lane runs a job inside its submit, so a job submitted in a turn that runs under the
                // capture mutex finds it held. The first Open is submitted by the turn that adopts the Confirm,
                // or by a turn of an open that waits to be sent.
                let opening = (duties.open == Open::Confirming && duties.writing)
                    || (duties.open == Open::Opening && !duties.writing);
                let hold = match duties.open {
                    Open::Opened => held.len() < 3,
                    _ => opening && held.is_empty(),
                };
                let sent = duties.open == Open::Opening && duties.writing;
                let stepping = duties.stepping;
                let exit = match hold {
                    true => (storage.with_suffix(|_| duties.turn(owner, now)))
                        .expect("the capture mutex"),
                    false => duties.turn(owner, now),
                };
                let opened = !sent && duties.open == Open::Opening && duties.writing;
                let stepped = !stepping && duties.stepping;
                if hold && (opened || stepped) {
                    held.push(turn);
                }
                free_behind += u32::from(held.len() == 3 && !hold && stepped);
                let lost = owner.report().lane_lost;
                if lost != last {
                    changed.push((turn, lost));
                    last = lost;
                }
                // The serve ends at the second Step submitted behind the last held one, so the report read here
                // holds the adoption of a Step that ran with the mutex free.
                exit.or((free_behind == 2).then_some(Exit::Stopped))
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
    });
    let placement = LostTries {
        placement: 1,
        ..LostTries::default()
    };
    let [one, two] = [1, 2].map(|sample| LostTries {
        sample,
        ..placement
    });
    let [open, first, second] = held[..] else {
        panic!("the turns of the three held submissions: {held:?}")
    };
    assert_eq!(
        changed,
        [(open + 1, placement), (first + 1, one), (second + 1, two)],
        "the report's counts change on the turn behind each held submission, by that job's lost try"
    );
}

struct Ahead {
    started_with_blocks_left: Option<u64>,
    single_free_slot: bool,
}

fn a_tenure_behind_publications_made_by_hand(
    publications: u64,
    (measured, earlier): ((u64, u64), [(u64, u64); 2]),
) -> Ahead {
    use crate::failover::takeover::tests::designate;
    use crate::host::serve::tests::inline;
    inline(|| {
        let (store, media) = warm_volume_certified(0);
        designate(&store, None);
        staged_over((store, media), |mut stage| {
            stage.rounds.write_once(&layout());
            let store = stage.store.clone();
            let mut duties = step_duties_on(&stage, store, Some(policy_every(NEVER)), STEP_US);
            duties.margin_only = false;
            let storage = stage.storage;
            let (mut churn, mut turn) = (Churn::new(), 0_u32);
            let (mut started, mut single) = (None, false);
            stage.serve_until(
                |_, _, _| {},
                |owner, now| {
                    turn += 1;
                    tick_fills(storage, now);
                    let read = storage.with_suffix(|log| (log.head(), log.headroom()));
                    let (_, room) = read.unwrap();
                    let left = room.map(|(left, _)| left);
                    let opened = duties.open == Open::Opened;
                    let capture = duties.capture.as_mut().unwrap();
                    let idle = matches!(capture.pass, Pass::Idle);
                    if opened && idle && capture.published < publications {
                        (capture.publish_due, capture.start_at) = (true, 0);
                    }
                    let ready = idle && capture.published == publications;
                    if ready {
                        capture.pace.rates = [(1, 100); 2];
                        capture.measured = Some(measured);
                        capture.earlier = earlier.map(|(run_us, beside_us)| (run_us, beside_us, 0));
                    }
                    let exit = duties.turn(owner, now);
                    let pass = &duties.capture.as_ref().unwrap().pass;
                    if ready && !matches!(pass, Pass::Idle) {
                        started = left;
                    }
                    if ready && duties.set_here() {
                        let set = duties.here();
                        single = set.free_slot().is_some() && !set.spare_slot();
                    }
                    if ready && started.is_none() {
                        churn.step(owner, storage, now);
                    }
                    let ended = started.is_some() || (ready && left == Some(0)) || turn > 3_000;
                    exit.or(ended.then_some(Exit::Stopped))
                },
            );
            Ahead {
                started_with_blocks_left: started,
                single_free_slot: single,
            }
        })
    })
}

#[test]
fn a_tenure_whose_cut_lies_outside_the_reach_publishes_twice_its_pass_ahead_of_the_bound_within_the_reach()
 {
    const UNITS: u64 = 2;
    const BLOCK_US: u64 = 100;
    let (margin, half) = (wide().margin, region() / 2);
    let fits = 2 * half - margin;
    assert!(margin + 2 < half && 2 * UNITS < fits, "the premise");
    for ((a_unit_us, beside_us), started) in [
        ((0, 0), Some(margin + 2)),
        ((2 * BLOCK_US, (fits - 2 * UNITS) * BLOCK_US), Some(half)),
        ((2 * BLOCK_US, (fits - 2 * UNITS) * BLOCK_US + 1), None),
    ] {
        let held_us = (UNITS - 1) * BLOCK_US;
        let lets_in = (beside_us + (UNITS * a_unit_us).max(held_us)).div_ceil(BLOCK_US);
        let ahead =
            a_tenure_behind_publications_made_by_hand(1, ((a_unit_us, beside_us), [(0, 0); 2]));
        assert_eq!(
            ahead.started_with_blocks_left, started,
            "the blocks left to the bound where the second pass starts: the case sets the tenure's measure by \
             hand, at a block each {BLOCK_US} microseconds, to {beside_us} microseconds beside the units and \
             {a_unit_us} for each of {UNITS} units, one for the pool's four members and one more, and the \
             policy holds the second unit {held_us} microseconds behind the first, so a pass lets in \
             {lets_in} blocks; the pass starts twice that and the margin of {margin} ahead of the bound, at \
             most half the region, {half} blocks, and no pass starts where it lets in more than {fits}"
        );
    }
}

#[test]
fn a_tenure_starts_its_pass_by_the_longest_of_its_last_three_measured_passes() {
    const UNITS: u64 = 2;
    const BLOCK_US: u64 = 100;
    let (margin, half) = (wide().margin, region() / 2);
    let fits = 2 * half - margin;
    assert!(margin + 2 < half && 2 * UNITS < fits, "the premise");
    let (short, long) = ((0, 0), (2 * BLOCK_US, (fits - 2 * UNITS) * BLOCK_US));
    for (measured, earlier, started) in [
        (short, [short, short], margin + 2),
        (long, [short, short], half),
        (short, [long, short], half),
        (short, [short, long], half),
    ] {
        let ahead = a_tenure_behind_publications_made_by_hand(1, (measured, earlier));
        assert_eq!(
            ahead.started_with_blocks_left,
            Some(started),
            "the blocks left to the bound where the second pass starts behind the measures {measured:?} and \
             {earlier:?}, the last pass first, at a block each {BLOCK_US} microseconds: the short pass lets in \
             the one block of the policy's hold and starts twice that and the margin of {margin} ahead, the \
             long pass lets in {fits} blocks and starts at half the region, {half}, and the longest of the \
             three places the start, so a tenure that reads its last pass alone starts {} blocks ahead in \
             the last two rows",
            margin + 2
        );
    }
}

#[test]
fn a_tenure_with_a_single_free_slot_publishes_none_ahead_of_its_bound() {
    let ahead_of_the_bound = wide().margin + 2;
    for (publications, single, started) in [(1, false, Some(ahead_of_the_bound)), (2, true, None)] {
        let ahead = a_tenure_behind_publications_made_by_hand(publications, ((0, 0), [(0, 0); 2]));
        assert_eq!(
            ahead.single_free_slot, single,
            "the premise: behind {publications} publications of the tenure, of three slots"
        );
        assert_eq!(
            ahead.started_with_blocks_left, started,
            "behind {publications} publications: the blocks left to the bound where a pass starts, the \
             margin and twice the one block that the policy's hold of the second unit lets in"
        );
    }
}
