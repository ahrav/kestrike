use std::cell::Cell;
use std::collections::BTreeSet;

use super::capture::{Pass, nanos};
use super::capture_tests::{CaptureDuties, shard_record};
use std::sync::atomic::Ordering;

use super::capture_tests::policy_every;
use super::step_tests::{
    Choices, Held, NEVER, Reached, cycle, run_cycle, step_duties, warm_objects,
};
use crate::failover::planned::{Deadline, ExitKind};
use crate::failover::records::{Layout, NamedCheckpoint, Reach, ShardRecord, Suffix};
use crate::failover::report::Resume;
use crate::failover::serving::{Cause, State};
use crate::host::Exit;
use crate::host::fallback::Fallback;
use crate::host::incarnation::Fell;
use crate::host::serve::loop_tests::{TestOwner, staged_over, staged_unsettled_as};
use crate::host::serve::tests::warm_volume_certified;
use crate::net::PeerId;
use crate::storage::checkpoint::{PlacementRefusal, ReserveRefusal, StageRefusal};
use crate::storage::device::sim::Media;
use crate::storage::next_start_fixture::Composition;
use crate::storage::owner_fixture::set_clock;
use crate::storage::store::Version;
use crate::storage::store::sim::{Arm, Shared};
use crate::storage::volume_fixture::{BUFFER, specs_with};
use crate::storage::{FillPublishError, InvalidateError, NextStart, SuffixShort};

thread_local! {
    static STARTED: Cell<Option<ExitKind>> = const { Cell::new(None) };
    static STARTS: Cell<u32> = const { Cell::new(0) };
}

thread_local! {
    pub(super) static STOPPED_OPEN: Cell<bool> = const { Cell::new(false) };
}

/// Whether the planted open stops on a `Chain` refusal of the suffix reservation, as a Confirm's refusal does.
pub(super) fn stopped_open() -> bool {
    STOPPED_OPEN.with(Cell::get)
}

thread_local! {
    static RESUMED: Cell<Option<Resume>> = const { Cell::new(None) };
    static RESUMES: Cell<u32> = const { Cell::new(0) };
    static LEAST_US: Cell<u64> = const { Cell::new(0) };
}

pub(super) fn least_us() -> u64 {
    LEAST_US.with(Cell::get)
}

struct Hosted(Composition);

impl super::Composes for Hosted {
    fn next_start(&mut self) -> NextStart<'_> {
        self.0.start()
    }
}

pub(super) fn hosted() -> Box<dyn super::Composes> {
    let pools = specs_with((16, BUFFER), (9, BUFFER), 4096, 2);
    let limits = Some(crate::storage::gate_fixture::limits());
    let next = Composition::over(pools, 1 << 26).changed(|next| next.limits = limits);
    Box::new(Hosted(next))
}

pub(super) fn resumed(reason: Resume) {
    RESUMED.with(|cell| cell.set(Some(reason)));
    RESUMES.with(|cell| cell.set(cell.get() + 1));
}

pub(super) fn started(kind: ExitKind) {
    STARTED.with(|cell| cell.set(Some(kind)));
    STARTS.with(|cell| cell.set(cell.get() + 1));
}

pub(crate) fn reset() {
    STARTED.with(|cell| cell.set(None));
    STARTS.with(|cell| cell.set(0));
    RESUMED.with(|cell| cell.set(None));
    RESUMES.with(|cell| cell.set(0));
}

/// The machines that started since the last [`reset`].
pub(crate) fn starts() -> u32 {
    STARTS.with(Cell::get)
}

pub(crate) fn resumes() -> u32 {
    RESUMES.with(Cell::get)
}

/// The kind of the last exit a machine started.
pub(crate) fn started_kind() -> Option<ExitKind> {
    STARTED.with(Cell::get)
}

/// The reason of the last resume.
pub(crate) fn resumed_reason() -> Option<Resume> {
    RESUMED.with(Cell::get)
}

/// A planted defect of the roll driver that a control runs a roll test against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Plant {
    /// The driver reads no queued PUT RESULT, so the roll leaves its stage 1 beside one.
    ResultsUnwaited,
    /// The driver withdraws where the machine resumes for the deadline.
    DeadlineWithdraws,
    /// The driver reads no queued result in stage 1 and withholds an acknowledged certify in `Sealed` while one is
    /// queued.
    SealedGate,
    /// The driver drops a seal whose one try of the capture mutex found it held, with no retry.
    SealDroppedWhenBusy,
    /// The driver feeds the closed log's evidence only at its own slot after the turn's clock reading, so a stop of
    /// mutations a later input of the turn returns reaches the next clock reading without it.
    UnopenedAtItsSlot,
    /// The driver holds every Publish outcome while a first PUT RESULT waits, one that resumes the tenure included.
    PublishOutcomesHeld,
    /// The driver's resume ends every session of the tenure in the turn it resumes.
    ResumeEndsSessions,
}

/// A capture mutex held across the first duties turn that a planned exit starts in `Sealed` (FP-HAND-06), and what
/// that turn and the turns after it showed. That turn's clock reading issues the machine's `Step::Seal`, and the
/// driver's one try of the mutex in the same turn finds it held.
#[derive(Debug, Default)]
pub(super) struct BusySeal {
    /// A turn that started in `Sealed` ran with the mutex held.
    held: bool,
    /// The seal stayed asked at the end of that turn.
    kept: bool,
    /// A later turn, with the mutex free, admitted the seal.
    retried: bool,
}

impl BusySeal {
    /// Whether the next turn runs with the capture mutex held: the drain is sealed and no earlier turn held it.
    pub(super) fn holds(&self, sealed: bool) -> bool {
        !self.held && sealed
    }

    /// Records a turn that ran with the mutex `held` and ended with the seal `asked`.
    pub(super) fn after(&mut self, held: bool, asked: bool) {
        if held {
            (self.held, self.kept) = (true, asked);
        } else if self.held && self.kept && !asked {
            self.retried = true;
        }
    }

    /// Each check that failed.
    pub(super) fn failures(&self) -> Vec<String> {
        [
            (
                self.held,
                "no turn started in Sealed with the capture mutex held",
            ),
            (
                self.kept,
                "the seal was dropped when the capture mutex was held",
            ),
            (self.retried, "no later turn admitted the seal"),
        ]
        .into_iter()
        .filter(|&(passed, _)| !passed)
        .map(|(_, failure)| failure.to_owned())
        .collect()
    }
}

thread_local! {
    static PLANTED: Cell<Option<Plant>> = const { Cell::new(None) };
}

/// Whether the running test planted `plant`.
pub(super) fn planted(plant: Plant) -> bool {
    PLANTED.with(Cell::get) == Some(plant)
}

pub(super) fn with_plant<T>(plant: Plant, f: impl FnOnce() -> T) -> T {
    PLANTED.with(|cell| cell.set(Some(plant)));
    let out = f();
    PLANTED.with(|cell| cell.set(None));
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Trigger {
    Handoff,
    Slot,
    /// A placement refusal planted after the tenure's first Publish.
    Placement,
    /// A placement refusal planted before any Publish of the tenure, so the roll leaves the delta region to the next
    /// tenure as the earlier tenures left it.
    Early,
    /// No plant: the tenure's own failed capture passes exhaust the checkpoint slots.
    Closed,
    /// The planted abrupt roll: the tenure withdraws in the turn of an acknowledged mutation, before its block seals
    /// and with no certify.
    Abrupt,
    /// An authenticated request to transfer the shard to the standby the tenure's record names.
    Transfer,
    /// [`Trigger::Transfer`]'s request to a tenure with one failed metadata write. The tenure ends in its own roll.
    StrayedTransfer,
    /// An authenticated request for a same-host restart.
    Requested,
    /// An authenticated request for a same-host restart, delivered to duties that hold no bound roll once the
    /// tenure's log has stayed closed and a capture start found no free checkpoint slot.
    RequestedClosed,
}

impl Trigger {
    pub(super) fn period(self) -> u64 {
        match self {
            Self::Slot => 1,
            Self::Placement => 1_000_000,
            Self::Handoff
            | Self::Early
            | Self::Closed
            | Self::Abrupt
            | Self::Transfer
            | Self::StrayedTransfer
            | Self::Requested
            | Self::RequestedClosed => NEVER,
        }
    }

    pub(super) fn plant(self, duties: &mut CaptureDuties<'_>) -> bool {
        match self {
            Self::Handoff | Self::Slot | Self::Closed | Self::Abrupt => true,
            Self::Transfer | Self::StrayedTransfer | Self::Requested | Self::RequestedClosed => {
                let Some(record) = duties.read.as_ref().map(|read| *read.value()) else {
                    return false;
                };
                let kind = match (self, record.standby) {
                    (Self::Transfer | Self::StrayedTransfer, Some(target)) => {
                        crate::failover::planned::Kind::Transfer { target }
                    }
                    (Self::Transfer | Self::StrayedTransfer, None) => return false,
                    _ => crate::failover::planned::Kind::Restart,
                };
                let bytes = super::transfer_tests::sealed(&record, kind, 1);
                duties.deliver(&bytes);
                true
            }
            Self::Placement | Self::Early => {
                let capture = duties.capture.as_ref().unwrap();
                let idle = matches!(capture.pass, Pass::Idle);
                let early = self == Self::Early || capture.published > 0;
                if !early || duties.writing || !idle || !duties.set_here() {
                    return false;
                }
                let placement = PlacementRefusal::Entries {
                    entries: 100,
                    cap: 82,
                };
                let refusal = StageRefusal::Reserve(ReserveRefusal::Placement(placement));
                let next = duties.stage_refused(1, refusal);
                duties.capture.as_mut().unwrap().pass = next;
                true
            }
        }
    }
}

pub(super) fn deadline() -> Deadline {
    Deadline::new(1 << 50).unwrap()
}

struct Rolled {
    kind: Option<ExitKind>,
    before: ShardRecord,
    rolled: ShardRecord,
    after: ShardRecord,
}

fn roll_then_restart(trigger: Trigger, seed: u64) -> Result<Rolled, String> {
    let volume = warm_volume_certified(0);
    let before = shard_record(&volume.0);
    let mut held: Held = warm_objects();
    let _run = crate::storage::device::sim::Run::hold(seed);
    let (mut choices, mut reached) = (Choices::of(seed), Reached::default());
    STARTED.with(|cell| cell.set(None));
    crate::host::serve::tests::inline(|| {
        let (volume, _, _) =
            run_cycle(volume, &mut held, &mut choices, &mut reached, Some(trigger))?;
        let kind = STARTED.with(Cell::get);
        let rolled = shard_record(&volume.0);
        let (volume, _, _) = cycle(volume, &mut held, &mut choices, &mut reached)?;
        let after = shard_record(&volume.0);
        Ok(Rolled {
            kind,
            before,
            rolled,
            after,
        })
    })
}

fn assert_rolled(trigger: Trigger) {
    let Rolled {
        kind,
        before,
        rolled,
        after,
    } = roll_then_restart(trigger, 7).unwrap_or_else(|failure| panic!("{trigger:?}: {failure}"));
    let publish = trigger == Trigger::Handoff;
    assert_eq!(
        kind,
        Some(ExitKind::Roll { publish }),
        "{trigger:?}: the roll's kind"
    );
    let kept = |record: &ShardRecord| (record.generation, record.active, record.owner);
    assert_eq!(
        kept(&rolled),
        kept(&before),
        "{trigger:?}: the roll keeps g, the volume and the owner"
    );
    assert_eq!(kept(&after), kept(&before), "{trigger:?}");
    assert_eq!(
        rolled.attempts,
        before.attempts + 1,
        "{trigger:?}: the rolled tenure's own restart is its one attempt"
    );
    assert_eq!(
        after.attempts,
        rolled.attempts + 1,
        "{trigger:?}: the restart runs at E + 1"
    );
    assert_eq!(
        rolled.standby, before.standby,
        "{trigger:?}: the roll names no other host"
    );
}

#[test]
fn a_roll_at_the_suffix_bound_restarts_at_e_plus_one_with_every_acknowledged_mutation() {
    assert_rolled(Trigger::Handoff);
}

#[test]
fn a_roll_with_no_free_slot_restarts_on_the_named_checkpoint_and_the_certified_suffix() {
    assert_rolled(Trigger::Slot);
}

#[test]
fn a_stage_refused_for_placement_rolls_to_a_restart_at_e_plus_one() {
    assert_rolled(Trigger::Placement);
}

#[test]
fn control_an_abrupt_roll_before_the_seal_loses_an_acknowledged_mutation() {
    let rolled = roll_then_restart(Trigger::Abrupt, 7);
    let failure = rolled
        .err()
        .expect("FP-HAND-09: the abrupt roll retained every acknowledged mutation");
    assert!(failure.contains(": served "), "{failure}");
}

/// Runs a tenure whose roll is due from its first turn, with `act` called after each turn, and returns its exit.
fn rolled_tenure(
    mut act: impl FnMut(
        &mut CaptureDuties<'_>,
        &mut crate::host::serve::loop_tests::TestOwner<'_>,
        &Shared,
        u64,
    ),
) -> Exit {
    staged_over(warm_volume_certified(0), |mut stage| {
        let store = stage.store.clone();
        let mut duties = step_duties(&stage, Some(policy_every(NEVER))).rolling(deadline(), 0);
        let storage = stage.storage;
        let (turns, mut raised) = (Cell::new(0), false);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                turns.set(turns.get() + 1);
                let turn = turns.get();
                if duties.open() == super::Open::Opened && !raised {
                    (duties.roll_due, raised) = (true, true);
                }
                let exit = duties.turn(owner, now);
                if exit == Some(Exit::Rerun(crate::host::Rerun::Planned)) {
                    let report = owner.authority_report();
                    assert_eq!(
                        (report.state, report.withdrawal, report.flip),
                        (State::Withdrawn, Some(Cause::Planned), None),
                        "the roll withdrew for Cause::Planned with no flip"
                    );
                }
                set_clock(storage, &[Some(nanos(now))]);
                act(&mut duties, owner, &store, turn);
                exit
            },
        );
        served.exit
    })
}

const SUCCESSOR_LEAST_US: u64 = 400_000;
const VIEW_US: u64 = crate::host::duties::tests::TEST_VIEW_US;

pub(super) fn mismatched() -> Box<dyn super::Composes> {
    let pools = specs_with((16, BUFFER), (9, BUFFER), 4096, 2);
    let limits = Some(crate::storage::gate_fixture::limits());
    let next = Composition::over(pools, 1 << 26)
        .changed(|next| next.limits = limits)
        .changed(|next| next.storage.volume.read_commands = 8);
    Box::new(Hosted(next))
}

/// The timestamps come from the turn clock during one tenure.
#[derive(Debug, Default)]
struct Succeeded {
    exit: Option<Exit>,
    opened: Option<u64>,
    bound: Option<u64>,
    started: Option<u64>,
    changes: u32,
    last_change: Option<u64>,
    removed: Option<u8>,
    refusal: Option<crate::storage::StartRefusal>,
    attempts: (u32, u32),
    standby: Option<crate::failover::records::Host>,
}

type World = ((Shared, Media), crate::storage::gate_fixture::Control);

fn taken_over() -> World {
    let volume = warm_volume_certified(0);
    let registry = crate::host::recover_tests::own_holds();
    crate::host::serve::tests::inline(|| {
        crate::host::serve::loop_tests::take_over(&registry, &volume.1, &volume.0);
    });
    let taken = shard_record(&volume.0);
    let c = crate::failover::takeover::tests::c_host();
    assert_eq!(
        (taken.owner, taken.standby, taken.reach),
        (c, None, Reach::Shared),
        "premise: the takeover's record"
    );
    (volume, registry)
}

fn successor_tenure(
    world: &World,
    (least_us, next): (u64, Option<Box<dyn super::Composes>>),
    (missing, changes): (&[u8], Option<u32>),
    failures: &mut Vec<String>,
) -> Succeeded {
    use super::step_tests::{fill, step_duties_for, tick_fills};
    use super::tests::Filling;
    use crate::host::recover_tests::Identity;
    use crate::host::serve::loop_tests::staged_restart_as;
    use crate::host::serve::tests::content;
    use crate::net::{Outcome as Fetched, SessionState};
    use crate::storage::WorkBudget;
    use crate::storage::warm_sim::{layout, object_key, region};
    use std::cell::RefCell;

    let c = Identity::standby();
    let wrong = RefCell::new(Vec::new());
    let mut left = Succeeded::default();
    STARTED.with(|cell| cell.set(None));
    let warm = (1, Some(super::capture_tests::replaced(1)));
    let reads: Vec<(u8, Option<Vec<u8>>)> = std::iter::once(warm)
        .chain(missing.iter().map(|n| (*n, None)))
        .collect();
    staged_restart_as(c, world.clone(), |mut stage| {
        stage.rounds.write_once(&layout());
        let store = stage.store.clone();
        left.attempts.0 = shard_record(&store).attempts;
        let mut duties = step_duties_for(&stage, Some(policy_every(NEVER)), c.host)
            .rolling(deadline(), least_us);
        if let Some(next) = next {
            duties = duties.composing(next);
        }
        let storage = stage.storage;
        let (stop, read) = (Cell::new(false), Cell::new(0_usize));
        let mut pending = None;
        let mut filling: Filling<'_> = None;
        let (mut key, mut refusing) = (11_u8, 0_u32);
        let (ended, _) = stage.serve_until(
            |rounds, _, halt| {
                if stop.get() {
                    halt.store(true, Ordering::Release);
                }
                let Some((n, wanted)) = reads.get(read.get()) else {
                    return;
                };
                let active = rounds.client.borrow().state() == SessionState::Active;
                if active && pending.is_none() {
                    pending = Some((rounds.get(*n), Vec::new()));
                }
                if let Some((id, bytes)) = pending.as_mut()
                    && let Some(outcome) = rounds.fetched(*id, bytes)
                {
                    let answered = match (outcome, wanted) {
                        (Fetched::Complete, Some(wanted)) => bytes == wanted,
                        (Fetched::Missing, None) => true,
                        _ => false,
                    };
                    if !answered {
                        let line = format!("object {n} read {outcome:?}");
                        wrong.borrow_mut().push(line);
                    }
                    read.set(read.get() + 1);
                    pending = None;
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                left.opened = left.opened.or(duties.open_from);
                left.refusal = duties.start_refused().or(left.refusal);
                let rolling = duties.roll_active()
                    || owner.draining().is_some()
                    || STARTED.with(Cell::get).is_some();
                if rolling {
                    left.started = left.started.or(Some(now));
                }
                let read_all = read.get() == reads.len();
                let opened = duties.open() == super::Open::Opened;
                if exit.is_some() || rolling || !read_all || !opened {
                    return exit;
                }
                let held =
                    (left.opened).is_some_and(|opened| now >= opened + 2 * SUCCESSOR_LEAST_US);
                stop.set(held || changes.is_some_and(|changes| left.changes >= changes));
                tick_fills(storage, now);
                let filled = fill(owner, storage, &mut filling, (key, &content(key, key)));
                let taken = match filled {
                    None if filling.is_none() => None,
                    None => return exit,
                    Some(Ok(())) => {
                        let mut budget = WorkBudget::new(1 << 20);
                        let removed = owner.invalidate(&object_key(key), 4, &mut budget);
                        Some(removed.map(drop))
                    }
                    Some(Err(FillPublishError::History(_))) => Some(Err(InvalidateError::History)),
                    Some(Err(other)) => {
                        let line = format!("a FILL of {key} refused {other:?}");
                        wrong.borrow_mut().push(line);
                        None
                    }
                };
                match taken {
                    Some(Ok(())) => {
                        (left.changes, left.last_change) = (left.changes + 1, Some(now));
                        (left.removed, refusing) = (Some(key), 0);
                    }
                    Some(Err(InvalidateError::History)) => refusing += 1,
                    Some(Err(other)) => {
                        let line = format!("a removal of {key} refused {other:?}");
                        wrong.borrow_mut().push(line);
                    }
                    None => {}
                }
                key = if key == 60 { 11 } else { key + 1 };
                let recorded = storage.with_suffix(|log| log.recorded()).unwrap();
                let head = storage.with_suffix(|log| log.head()).unwrap();
                if refusing >= 4 && head == recorded.start + region() {
                    left.bound = left.bound.or(Some(now));
                }
                exit
            },
        );
        left.exit = Some(ended.exit);
        let after = shard_record(&store);
        (left.attempts.1, left.standby) = (after.attempts, after.standby);
    });
    failures.extend(wrong.into_inner());
    left
}

fn successor_tenures(least_us: u64) -> Vec<String> {
    let world = taken_over();
    let mut failures = Vec::new();
    let mut removed = Vec::new();
    for tenure in 1..=2 {
        let rolling = (least_us, Some(hosted()));
        let left = successor_tenure(&world, rolling, (&removed, None), &mut failures);
        let Some(opened) = left.opened else {
            failures.push(format!("tenure {tenure}: no open, {left:?}"));
            return failures;
        };
        let due = opened + SUCCESSOR_LEAST_US;
        let early = left.started.is_some_and(|started| started < due);
        let ended = left.bound.is_some_and(|bound| bound < due);
        if !early && (!ended || left.changes == 0) {
            failures.push(format!("tenure {tenure}: premise, {left:?}"));
        }
        match left.started {
            Some(started) if started < due => failures.push(format!(
                "tenure {tenure}: a roll started inside the least period, at {started} of {opened} to {due}"
            )),
            Some(started) if started < due + VIEW_US => {}
            started => failures.push(format!(
                "tenure {tenure}: the roll started at {started:?}, due at {due}"
            )),
        }
        let planned = left.exit == Some(Exit::Rerun(crate::host::Rerun::Planned));
        if !planned || left.attempts.1 != left.attempts.0 || left.standby.is_some() {
            failures.push(format!("tenure {tenure}: ended {left:?}"));
        }
        removed = left.removed.into_iter().collect();
    }
    let third = (least_us, Some(hosted()));
    let last = successor_tenure(&world, third, (&removed, Some(8)), &mut failures);
    if last.changes < 8 || last.exit != Some(Exit::Stopped) {
        failures.push(format!("tenure 3: {last:?}"));
    }
    failures
}

#[test]
fn a_successor_with_no_standby_rolls_at_its_journals_end_a_least_period_behind_its_open_and_takes_changes_again()
 {
    let failures = successor_tenures(SUCCESSOR_LEAST_US);
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn control_a_roll_that_waits_no_least_period_rolls_at_once_in_each_tenure() {
    let failures = successor_tenures(0);
    for tenure in 1..=2 {
        let early = format!("tenure {tenure}: a roll started inside the least period");
        assert!(
            failures.iter().any(|failure| failure.starts_with(&early)),
            "FP-HAND-09: {failures:#?}"
        );
    }
}

#[test]
fn a_successor_whose_next_start_is_refused_or_uncomposed_starts_no_roll_at_its_journals_end() {
    for (case, next, refused) in [
        ("a refused composition", Some(mismatched()), true),
        ("no composition", None, false),
    ] {
        let world = taken_over();
        let mut failures = Vec::new();
        let left = successor_tenure(&world, (0, next), (&[], None), &mut failures);
        assert_eq!(failures, Vec::<String>::new(), "{case}");
        assert!(left.bound.is_some() && left.changes > 0, "{case}: {left:?}");
        assert_eq!(left.started, None, "{case}: {left:?}");
        assert_eq!(left.exit, Some(Exit::Stopped), "{case}: {left:?}");
        assert_eq!(left.refusal.is_some(), refused, "{case}: {left:?}");
        assert_eq!(left.attempts.1, left.attempts.0, "{case}: {left:?}");
    }
}

/// The Publish that drops the tenure's suffix from the record at the log's bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dropped {
    /// The time ceiling triggers the capture pass that drops the tenure's suffix.
    Ceiling,
    Outage,
}

fn rolled_after_a_cut_at_the_bound(dropped: Dropped) -> Vec<String> {
    use super::step_tests::Churn;
    use crate::failover::takeover::tests::designate;

    /// The wait budget in turns. It restarts when the test observes the bound and again when it names the standby.
    const PATIENCE: u64 = 4_000;
    let volume = warm_volume_certified(0);
    let standby = shard_record(&volume.0).standby;
    assert!(standby.is_some(), "the fixture names a standby");
    designate(&volume.0, None);
    RESUMED.with(|cell| cell.set(None));
    let stalled = Cell::new(false);
    staged_over(volume, |mut stage| {
        stage.rounds.write_once(&crate::storage::warm_sim::layout());
        let store = stage.store.clone();
        let policy = policy_every(20_000_000);
        let mut duties = step_duties(&stage, Some(policy)).rolling(deadline(), 0);
        let storage = stage.storage;
        let mut churn = Churn::new();
        let (mut turn, mut waiting_from) = (0_u64, 0_u64);
        let (mut bound, mut named, mut resumed) = (None::<u64>, false, None::<bool>);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if stalled.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                turn += 1;
                let outage = dropped == Dropped::Outage && resumed.is_none();
                if outage && duties.roll_sealed() {
                    store.0.borrow_mut().unschedule();
                    for _ in 0..3 {
                        store.schedule(Arm::Unavailable);
                    }
                }
                let exit = duties.turn(owner, now);
                store.0.borrow_mut().unschedule();
                let session = owner.tenure().get();
                let record = shard_record(&store);
                let own =
                    (record.ancestry.as_slice().iter()).any(|suffix| suffix.session == session);
                if outage && RESUMED.with(Cell::get).is_some() {
                    resumed = Some(!own);
                }
                if duties.open() != super::Open::Opened {
                    return exit;
                }
                let Some(bound) = bound else {
                    churn.step(owner, storage, now);
                    let reached = storage.with_suffix(|log| (log.head(), log.bound()));
                    if let Ok((head, end)) = reached
                        && churn.refusing >= 4
                        && head == end
                    {
                        (bound, waiting_from) = (Some(end), turn);
                    }
                    return exit;
                };
                let cut = !own && record.cut == bound;
                if !named && cut {
                    designate(&store, standby);
                    (named, waiting_from) = (true, turn);
                }
                stalled.set(turn > waiting_from + PATIENCE);
                exit
            },
        );
        let mut failures = Vec::new();
        if bound.is_none() {
            failures.push("the log stayed below the bound".to_owned());
        }
        if !named {
            failures.push("the record kept the tenure's suffix at the bound".to_owned());
        }
        if dropped == Dropped::Outage && resumed != Some(true) {
            failures.push(format!(
                "the outage resumed the roll over a record that dropped the tenure's suffix: {resumed:?}"
            ));
        }
        if served.exit != Exit::Rerun(crate::host::Rerun::Planned) {
            failures.push(format!("the tenure at its bound ended {:?}", served.exit));
        }
        failures
    })
}

#[test]
fn a_tenure_whose_publish_cut_at_the_bound_rolls_once_a_read_names_a_standby() {
    let failures = rolled_after_a_cut_at_the_bound(Dropped::Ceiling);
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn a_roll_whose_publish_cut_at_the_bound_runs_again_after_a_lost_certify() {
    let failures = rolled_after_a_cut_at_the_bound(Dropped::Outage);
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn a_roll_s_certify_waits_for_the_page_completion_in_flight() {
    use super::cover_tests::{entry, exclusive, hold, key_on, pages};

    const SEALED_TURNS_HELD: u32 = 4;
    let (mut in_flight, mut sealed) = (false, 0_u32);
    let exit = staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = step_duties(&stage, Some(policy_every(NEVER))).rolling(deadline(), 0);
        let storage = stage.storage;
        let (mut turn, mut held, mut planted) = (0_u32, false, false);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                turn += 1;
                assert!(turn < 20_000, "the roll stalled");
                set_clock(storage, &[Some(nanos(now))]);
                let session = owner.tenure().get();
                let viewed = duties.rolling.as_ref().and_then(|roll| roll.viewed);
                let own = viewed.is_some_and(|record| {
                    (record.ancestry.as_slice().iter()).any(|suffix| suffix.session == session)
                });
                if own && !held {
                    let pages = pages(owner);
                    hold(owner, entry(key_on(0, pages, 0)));
                    duties.lane.inline_mut().hold();
                    held = true;
                }
                let exit = duties.turn(owner, now);
                exclusive(&duties);
                in_flight |= held && duties.paging && duties.lane.inline_mut().held() > 0;
                if in_flight && !planted {
                    planted = Trigger::Early.plant(&mut duties);
                }
                sealed += u32::from(duties.roll_sealed());
                if sealed == 1 {
                    assert!(
                        duties.paging,
                        "the page write is in flight at the stop of mutations"
                    );
                }
                if !in_flight || sealed >= SEALED_TURNS_HELD {
                    while duties.lane.inline_mut().release() {}
                }
                exit
            },
        );
        served.exit
    });
    assert!(in_flight, "a page write was in flight before the roll");
    assert!(
        sealed >= SEALED_TURNS_HELD,
        "the roll sealed {sealed} turns"
    );
    assert_eq!(exit, Exit::Rerun(crate::host::Rerun::Planned));
}

/// A roll's certify waits for an idle lane: a view that falls due after the roll's start goes out first and its
/// completion stays on the lane, and the sealed roll submits no certify while that view is unadopted, so a certify
/// is the lane's one outstanding job at its submit. The certify goes out once the view is adopted, and the roll
/// ends the tenure with `Rerun::Planned`.
#[test]
fn a_roll_s_certify_waits_for_the_adoption_of_a_view() {
    const SEALED_TURNS_HELD: u32 = 4;
    let (mut beside, mut sealed) = (false, 0_u32);
    let exit = staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = step_duties(&stage, Some(policy_every(NEVER))).rolling(deadline(), 0);
        let storage = stage.storage;
        let (mut turn, mut planted, mut held) = (0_u32, false, false);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                turn += 1;
                assert!(turn < 20_000, "the roll stalled");
                set_clock(storage, &[Some(nanos(now))]);
                if duties.open() == super::Open::Opened && !planted {
                    planted = Trigger::Early.plant(&mut duties);
                }
                if duties.roll_active() && !held && duties.lane.outstanding() == 0 {
                    duties.view_at = now;
                    duties.lane.inline_mut().hold();
                    held = true;
                }
                let exit = duties.turn(owner, now);
                // From `Sealed` the suffix step pauses, so `stepping` marks the certify.
                let certifying = duties.roll_sealed() && duties.stepping;
                beside |= certifying && duties.lane.outstanding() > 1;
                if held && duties.viewing.is_some() {
                    sealed += u32::from(duties.roll_sealed());
                }
                if sealed >= SEALED_TURNS_HELD {
                    while duties.lane.inline_mut().release() {}
                }
                exit
            },
        );
        served.exit
    });
    assert!(
        sealed >= SEALED_TURNS_HELD,
        "the roll sealed {sealed} turns beside the unadopted view"
    );
    assert!(!beside, "a certify beside another unadopted job");
    assert_eq!(exit, Exit::Rerun(crate::host::Rerun::Planned));
}

/// When the link toward the client admits sends again in a roll beside a queued PUT RESULT.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Opens {
    /// After the roll held its stage 1 for this many turns.
    InStageOne(u32),
    /// On the turn after the roll resumed.
    AfterTheResume,
}

/// A roll beside a published wire fill whose first PUT RESULT waits behind blocked sends: the client uploads an
/// empty object, sends toward it block once it holds the owner's READY, the fill publishes, and the tenure then
/// raises a roll with or without a capture (`publish`) under a deadline of `cap_us`. The link opens as `opens` says.
/// Checks RESULT-BEFORE-WITHDRAWAL: the roll holds stage 1 while the result waits, leaves it only after a send took
/// the result, and resumes for the deadline with `E`, the sessions and the authority unchanged when the link stays
/// blocked that long. The client's upload ends `Published` and the tenure `Rerun::Planned`. Returns each check that
/// failed.
fn roll_beside_a_queued_result(publish: bool, opens: Opens, cap_us: u64) -> Vec<String> {
    roll_beside_a_queued_result_left(publish, opens, cap_us, 0).0
}

/// The first turn after a roll started on which the authority left `Serving`: that turn's clock reading less the
/// roll's deadline, whether a first PUT RESULT waited before that turn's duties ran, and the withdrawal's cause.
type LeftServing = (i128, bool, Option<Cause>);

/// [`roll_beside_a_queued_result`] with the first turn after the roll started on which the authority left `Serving`:
/// that turn's clock reading less the roll's deadline, whether a first PUT RESULT waited before that turn's duties
/// ran, and the withdrawal's cause. Each turn of the running roll that samples the clock less than `pause_us` ahead
/// of the roll's deadline pauses for `pause_us` between its sample and its steps, and the next turn samples the
/// clock behind that pause; with `pause_us` zero no turn pauses.
fn roll_beside_a_queued_result_left(
    publish: bool,
    opens: Opens,
    cap_us: u64,
    pause_us: u64,
) -> (Vec<String>, Option<LeftServing>) {
    use crate::net::link::Faults;
    use crate::net::{DrainStage, SessionState, UploadOutcome};
    use crate::storage::CacheVersion;
    use std::cell::RefCell;

    const FILLED: u8 = 200;
    RESUMED.with(|cell| cell.set(None));
    STARTED.with(|cell| cell.set(None));
    let failures = RefCell::new(Vec::<String>::new());
    let fail = |failure: String| failures.borrow_mut().push(failure);
    let upload = Cell::new(None);
    let skipped = Cell::new(0);
    let (prepared, open, outcome) = (Cell::new(false), Cell::new(false), Cell::new(None));
    let blocked = Faults {
        would_block: 100,
        ..Faults::default()
    };
    let exit = staged_over(warm_volume_certified(0), |mut stage| {
        let deadline = Deadline::new(cap_us).unwrap();
        let mut duties = step_duties(&stage, Some(policy_every(NEVER))).rolling(deadline, 0);
        let storage = stage.storage;
        let (mut raised, mut held, mut left, mut resumed) = (false, 0_u32, false, false);
        let (mut before, mut started_at) = (None, None::<u64>);
        let mut first = None;
        let mut left_serving = None;
        let (served, _) = stage.serve_until(
            |rounds, turn, _| {
                rounds.skip.set(rounds.skip.get() + skipped.take());
                let now = turn * crate::host::serve::loop_tests::ROUND_US;
                let mut client = rounds.client.borrow_mut();
                if upload.get().is_none() && client.state() == SessionState::Active {
                    let key = crate::storage::warm_sim::object_key(FILLED);
                    upload.set(client.put(key, CacheVersion(0), now, 30_000_000).ok());
                }
                if let Some(id) = upload.get() {
                    if !prepared.get() && client.prepare(id, 0, 0, 60_000).is_ok() {
                        prepared.set(true);
                        rounds.fault_toward_client(blocked);
                    }
                    if outcome.get().is_none() {
                        outcome.set(client.put_outcome(id));
                    }
                }
                if open.replace(false) {
                    rounds.fault_toward_client(Faults::default());
                }
            },
            |owner, now| {
                set_clock(storage, &[Some(nanos(now))]);
                let epochs = [0, 1].map(|peer| owner.session_epoch(PeerId(peer)));
                if owner.put_results_queued() && !raised {
                    raised = match publish {
                        true => {
                            duties.roll_due = duties.open() == super::Open::Opened;
                            duties.roll_due
                        }
                        false => Trigger::Early.plant(&mut duties),
                    };
                    before = raised.then(|| (owner.tenure().target(), epochs));
                }
                let owed_before = owner.put_results_queued();
                let paused_us = match started_at {
                    Some(at) if now + pause_us >= at + cap_us => pause_us,
                    _ => 0,
                };
                let (exit, _) =
                    super::tests::turn_behind_a_pause(&mut duties, owner, now, paused_us);
                skipped.set(paused_us);
                if duties.roll_active() {
                    started_at.get_or_insert(now);
                    first = first.or(STARTED.with(Cell::get));
                }
                let report = owner.authority_report();
                if raised && left_serving.is_none() && report.state != State::Serving {
                    let due = started_at.map_or(0, |at| at + cap_us);
                    left_serving = Some((
                        i128::from(now) - i128::from(due),
                        owed_before,
                        report.withdrawal,
                    ));
                }
                let owed = owner.put_results_queued();
                let stage = owner.draining();
                if raised && !left && (stage == Some(DrainStage::Mutations) || exit.is_some()) {
                    left = true;
                    if owed {
                        fail("RESULT-BEFORE-WITHDRAWAL: the roll left stage 1 beside a queued result".into());
                    }
                }
                if stage == Some(DrainStage::Fills) && owed {
                    held += 1;
                    if opens == Opens::InStageOne(held) {
                        open.set(true);
                    }
                }
                if let Some(reason) = RESUMED.with(Cell::take)
                    && !resumed
                {
                    resumed = true;
                    let report = owner.authority_report();
                    // The sessions are sampled after the turn that resumed.
                    let after = [0, 1].map(|peer| owner.session_epoch(PeerId(peer)));
                    let kept = after[0].is_some() && Some((owner.tenure().target(), after)) == before;
                    if reason != Resume::Deadline
                        || report.state != State::Serving
                        || stage.is_some()
                        || !kept
                        || !owed
                    {
                        fail(format!(
                            "the resume: {reason:?}, {:?}, stage {stage:?}, tenure and sessions kept {kept}, \
                             result queued {owed}",
                            report.state
                        ));
                    }
                    // The machine's deadline is the roll's start plus the cap; the resume comes on the first turn
                    // whose reading at the roll's step, its sample plus its pause, is at or past it.
                    let due = started_at.map(|at| at + cap_us);
                    let round = crate::host::serve::loop_tests::ROUND_US;
                    let read = now + paused_us;
                    if !due.is_some_and(|due| (due..due + round).contains(&read)) {
                        fail(format!(
                            "the resume came in the turn sampled at {now}, whose step read the clock at {read}; \
                             the deadline is {due:?}"
                        ));
                    }
                    started_at = None;
                    open.set(opens == Opens::AfterTheResume);
                }
                exit
            },
        );
        if (opens == Opens::AfterTheResume) != resumed {
            fail(format!(
                "RESULT-BEFORE-WITHDRAWAL: the roll resumed: {resumed}, after holding stage 1 for {held} turns"
            ));
        }
        if held == 0 {
            fail("the roll never held stage 1 beside the queued result".into());
        }
        (served.exit, left_serving, first, resumed)
    });
    let (exit, left_serving, first, resumed) = exit;
    let started = STARTED.with(Cell::get);
    let last = ExitKind::Roll {
        publish: publish && !resumed,
    };
    if (first, started) != (Some(ExitKind::Roll { publish }), Some(last)) {
        fail(format!(
            "the first roll started as {first:?}, the last as {started:?}"
        ));
    }
    if outcome.get() != Some(UploadOutcome::Published) {
        fail(format!("the client's upload ended {:?}", outcome.get()));
    }
    if exit != Exit::Rerun(crate::host::Rerun::Planned) {
        fail(format!("the tenure ended {exit:?}"));
    }
    (failures.into_inner(), left_serving)
}

/// A roll, with and without a capture, holds its stage 1 while a published fill's first PUT RESULT waits behind
/// blocked sends, leaves it once a send took the result, and ends the tenure with the client's upload `Published`.
#[test]
fn a_roll_holds_stage_one_until_a_queued_put_result_is_sent() {
    for publish in [true, false] {
        let failures = roll_beside_a_queued_result(publish, Opens::InStageOne(40), 1 << 50);
        assert!(failures.is_empty(), "publish {publish}: {failures:#?}");
    }
}

/// The control: a driver that reads no queued result leaves stage 1 beside one and withdraws with it unsent, so the
/// client's upload never reads `Published`.
#[test]
fn control_a_roll_that_reads_no_queued_result_leaves_stage_one_beside_it() {
    for publish in [true, false] {
        let failures = with_plant(Plant::ResultsUnwaited, || {
            roll_beside_a_queued_result(publish, Opens::InStageOne(40), 1 << 50)
        });
        let left = "RESULT-BEFORE-WITHDRAWAL: the roll left stage 1 beside a queued result";
        assert!(
            failures.iter().any(|failure| failure == left),
            "publish {publish}: {failures:#?}"
        );
    }
}

/// The deadline of a roll's stage 1 beside a queued result.
const STAGE_ONE_CAP_US: u64 = 400 * crate::host::serve::loop_tests::ROUND_US;

/// A link that stays blocked to the roll's deadline resumes the tenure in place: the reason is `deadline`,
/// admission reopens, the authority stays `Serving`, and `E` and the sessions are unchanged. The result is sent
/// once the link opens, and the due roll then runs again and ends the tenure.
#[test]
fn a_roll_whose_queued_put_result_outlasts_the_deadline_resumes_in_place() {
    for publish in [true, false] {
        let failures =
            roll_beside_a_queued_result(publish, Opens::AfterTheResume, STAGE_ONE_CAP_US);
        assert!(failures.is_empty(), "publish {publish}: {failures:#?}");
    }
}

/// A roll with no capture holds its stage 1 beside a queued first PUT RESULT only while the clock at the roll's
/// step reads short of the roll's deadline. The turn here that samples the clock less than the pause ahead of the
/// deadline pauses past it before its steps, with the result still queued: the roll resumes `deadline` in that
/// turn, in place. An owner that judges that hold on the turn's sample would keep the step's reading from the
/// machine in that turn and resume in a later one, behind the deadline.
#[test]
fn a_roll_held_by_a_queued_result_whose_turn_pauses_past_its_deadline_resumes_in_that_turn() {
    let (failures, _) = roll_beside_a_queued_result_left(
        false,
        Opens::AfterTheResume,
        STAGE_ONE_CAP_US,
        HELD_PAUSE_US,
    );
    assert!(failures.is_empty(), "{failures:#?}");
}

/// The control: a driver that withdraws where the machine resumes for the deadline ends the tenure with the result
/// unsent and no resume. The authority leaves `Serving` for `Cause::Planned` on the first turn at or past the roll's
/// deadline, with the result queued before that turn's duties ran, and the tenure ends `Rerun::Planned`.
#[test]
fn control_a_roll_that_withdraws_at_the_deadline_abandons_the_queued_result() {
    let round = i128::from(crate::host::serve::loop_tests::ROUND_US);
    for publish in [true, false] {
        let (failures, left) = with_plant(Plant::DeadlineWithdraws, || {
            roll_beside_a_queued_result_left(publish, Opens::AfterTheResume, STAGE_ONE_CAP_US, 0)
        });
        let (late, owed, cause) = left.expect("the authority left Serving");
        assert!(
            (0..round).contains(&late),
            "publish {publish}: withdrew {late} us past the deadline"
        );
        assert!(
            owed,
            "publish {publish}: no result waited at the withdrawal"
        );
        assert_eq!(cause, Some(Cause::Planned), "publish {publish}");
        assert!(
            !failures
                .iter()
                .any(|failure| failure.starts_with("the roll never held stage 1")
                    || failure.starts_with("the tenure ended")),
            "publish {publish}: {failures:#?}"
        );
        assert!(
            failures
                .iter()
                .any(|failure| failure
                    .starts_with("RESULT-BEFORE-WITHDRAWAL: the roll resumed: false")),
            "publish {publish}: {failures:#?}"
        );
        assert!(
            failures
                .iter()
                .any(|failure| failure.starts_with("the client's upload ended")),
            "publish {publish}: {failures:#?}"
        );
    }
}

/// The outcome of a capture pass that outlasts the deadline of the roll that started it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LatePass {
    /// The pass publishes below the log's bound. The record keeps the tenure's suffix.
    Published,
    /// The log stands at its bound when the roll starts. The pass's Publish cuts at the bound and drops the
    /// tenure's suffix from the record.
    PublishedAtTheBound,
    StandingAtTheBound,
    /// The store leaves the pass's `Publish` unanswered and uncommitted.
    Unpublished,
    /// A restart request starts the first planned exit's pass.
    Requested,
}

type Filled = Result<(), FillPublishError>;
type Removed = Result<bool, InvalidateError>;

/// The observations of one tenure whose first planned exit runs under [`LATE_CAP_US`].
struct RolledLate {
    session: u64,
    /// The keys of the FILL and of the INVALIDATE that `window` holds the outcomes of, in this order.
    late_keys: [u8; 2],
    capture_named_at_start: Option<u32>,
    /// The kind of each planned exit, in start order.
    kinds: Vec<ExitKind>,
    /// The first resume's reason and whether a pass was running that turn.
    resumed: Option<(Resume, bool)>,
    stages_from_first_exit: BTreeSet<(u32, u32)>,
    /// The outcomes of the FILL and the INVALIDATE between the first resume and the next planned exit's start.
    /// `Ok(true)` is an INVALIDATE that removed its object.
    window: (Option<Filled>, Option<Removed>),
    /// Whether the stored record held a suffix of the tenure when the last roll started.
    suffixed: bool,
    above: Vec<u64>,
    exit: Exit,
}

/// The first roll's capture pass starts before this deadline and outlasts it.
const LATE_CAP_US: u64 = 10 * crate::host::serve::loop_tests::ROUND_US;

fn invalidated(owner: &mut TestOwner<'_>, n: u8) -> Removed {
    let mut budget = crate::storage::WorkBudget::new(1 << 20);
    let removal = owner.invalidate(&crate::storage::warm_sim::object_key(n), 4, &mut budget);
    removal.map(|removal| removal.removed.is_some())
}

/// The tenure fills object `keys[0]` and invalidates object `keys[1]`, then starts its first planned exit under
/// [`LATE_CAP_US`]: a restart request for [`LatePass::Requested`], and a roll otherwise. After a first resume and
/// before the next planned exit, the tenure asks for the FILL of object `keys[2]` and then for the INVALIDATE of
/// object `keys[3]`. `late` sets the outcome of the first exit's pass.
fn late_tenure(
    late: LatePass,
    volume: (Shared, Media),
    held: &mut Held,
    keys: [u8; 4],
) -> (RolledLate, (Shared, Media)) {
    use super::capture_tests::Unanswered;
    use super::step_tests::{Churn, STEP_US, fill, step_duties_on, tick_fills, versioned};
    use super::transfer_tests::{key, sealed};
    use crate::failover::planned::Kind;
    use crate::failover::takeover::tests::designate;
    use crate::storage::Quiesced;

    let start = shard_record(&volume.0);
    assert!(start.standby.is_some(), "the fixture names a standby");
    let standby = start.standby;
    designate(&volume.0, None);
    reset();
    let (exit, (session, kinds, resumed, stages, window, suffixed, above), volume) =
        staged_over(volume, |mut stage| {
            stage.rounds.write_once(&crate::storage::warm_sim::layout());
            let store = Unanswered::over(&stage.store, Arm::Timeout { commit: false });
            let armed = std::rc::Rc::clone(&store.armed);
            let short = Deadline::new(LATE_CAP_US).unwrap();
            let mut duties =
                step_duties_on(&stage, store, Some(policy_every(NEVER)), STEP_US).rolling(short, 0);
            if late == LatePass::Requested {
                duties = duties.requesting(key(), short);
            }
            let (storage, shared) = (stage.storage, stage.store.clone());
            let (mut churn, mut filling, mut earlier) = (Churn::new(), None, 0_u8);
            let (mut kinds, mut resumed) = (Vec::new(), None);
            let mut stages = BTreeSet::new();
            let (mut filled, mut removed, mut suffixed) = (None, None, false);
            let (mut above, mut session) = (Vec::new(), 0);
            let (served, _) = stage.serve_until(
                |_, _, _| {},
                |owner, now| {
                    tick_fills(storage, now);
                    let opened = duties.open() == super::Open::Opened;
                    match earlier {
                        _ if !opened => {}
                        0 => {
                            let object = versioned(keys[0], 1);
                            if let Some(filled) =
                                fill(owner, storage, &mut filling, (keys[0], &object))
                            {
                                assert_eq!(filled, Ok(()), "the FILL ahead of the roll");
                                held.insert(keys[0], object);
                                earlier = 1;
                            }
                        }
                        1 => {
                            assert_eq!(invalidated(owner, keys[1]), Ok(true));
                            held.remove(&keys[1]);
                            earlier = 2;
                        }
                        2 if matches!(
                            late,
                            LatePass::PublishedAtTheBound | LatePass::StandingAtTheBound
                        ) =>
                        {
                            churn.step(owner, storage, now);
                            let ends = storage.with_suffix(|log| (log.head(), log.bound()));
                            let full = matches!(ends, Ok((head, bound)) if head == bound);
                            earlier += u8::from(churn.refusing >= 4 && full);
                        }
                        2 | 3 => {
                            designate(&shared, standby);
                            match late {
                                LatePass::Requested => {
                                    duties.deliver(&sealed(
                                        &shard_record(&shared),
                                        Kind::Restart,
                                        1,
                                    ));
                                }
                                _ => duties.roll_due = true,
                            }
                            earlier = 4;
                        }
                        _ => {}
                    }
                    if resumed.is_some() && kinds.len() == 1 {
                        let object = versioned(keys[2], 2);
                        if filled.is_none() {
                            filled = fill(owner, storage, &mut filling, (keys[2], &object));
                            if filled == Some(Ok(())) {
                                held.insert(keys[2], object);
                            }
                        } else if removed.is_none() {
                            removed = Some(invalidated(owner, keys[3]));
                            if removed == Some(Ok(true)) {
                                held.remove(&keys[3]);
                            }
                        }
                        let pass = &duties.capture.as_ref().unwrap().pass;
                        let proving = matches!(pass, Pass::Proving { .. });
                        armed.set(late == LatePass::Unpublished && proving);
                    }
                    let head = storage.with_suffix(|log| log.head()).ok();
                    let ahead = head.map(|head| head.saturating_sub(shard_record(&shared).cut));
                    let exit = duties.turn(owner, now);
                    if starts() as usize > kinds.len() {
                        kinds.extend(started_kind());
                        above.extend(ahead);
                        session = owner.tenure().get();
                        suffixed = own_suffix(&shard_record(&shared), session).is_some();
                    }
                    let pass = &duties.capture.as_ref().unwrap().pass;
                    if let Pass::Writing {
                        counter, staged, ..
                    }
                    | Pass::Proving { counter, staged } = pass
                        && !kinds.is_empty()
                    {
                        stages.insert((*counter, staged.slot()));
                    }
                    let running = !matches!(pass, Pass::Idle | Pass::Finishing { .. });
                    if resumed.is_none() {
                        resumed = resumed_reason().map(|reason| (reason, running));
                    }
                    duties.roll_due |= resumed.is_some();
                    exit
                },
            );
            assert!(
                matches!(&served.teardown, Ok(shutdown) if shutdown.proof == Quiesced::AllReturned),
                "the tenure ends with every device command returned"
            );
            let volume = (stage.store.clone(), stage.media.clone());
            let window = (filled, removed);
            let seen = (session, kinds, resumed, stages, window, suffixed, above);
            (served.exit, seen, volume)
        });
    let rolled = RolledLate {
        session,
        late_keys: [keys[2], keys[3]],
        capture_named_at_start: start.checkpoint.map(|named| named.capture),
        kinds,
        resumed,
        stages_from_first_exit: stages,
        window,
        suffixed,
        above,
        exit,
    };
    (rolled, volume)
}

pub(super) fn own_suffix(record: &ShardRecord, session: u64) -> Option<Suffix> {
    let mut suffixes = record.ancestry.as_slice().iter();
    suffixes.find(|suffix| suffix.session == session).copied()
}

/// Checks what a request's try that ended at its deadline leaves for the next load of `volume`. The record names the
/// checkpoint of that try's pass, which holds the object of the late INVALIDATE and not the one of the late FILL, and
/// each block from the cut to the certified end of the tenure's suffix decodes to whole records. Returns the LSN of
/// the block that holds both late changes.
fn block_of_the_late_changes(rolled: &RolledLate, (store, media): &(Shared, Media)) -> u64 {
    use crate::storage::warm_sim::{
        SuffixRecord, block_records_at, block_unit, checkpoint_entries, invalidation_of,
        object_key, storage,
    };
    let record = shard_record(store);
    let named = record.checkpoint.expect("the record names a checkpoint");
    assert_eq!(named.session, rolled.session);
    let passes = &rolled.stages_from_first_exit;
    assert!(
        passes.contains(&(named.capture, named.slot)),
        "the record names the checkpoint of the request's pass: {named:?}, {passes:?}"
    );
    let [filled, removed] = rolled.late_keys.map(object_key);
    let entries = checkpoint_entries(&storage(1), media, (record.shard, named));
    let entry = |key| entries.iter().find(|entry| entry.key == key);
    assert_eq!(entry(filled), None, "the checkpoint precedes the late FILL");
    let removal = entry(removed).expect("the checkpoint precedes the late INVALIDATE");
    let removal = invalidation_of(removal);
    let own = own_suffix(&record, rolled.session);
    let own = own.expect("the ancestry holds the tenure's own suffix");
    let media = media.borrow();
    let read = |lsn| {
        let unit = block_unit(lsn) as usize;
        (lsn, block_records_at(&media, unit, rolled.session, lsn))
    };
    let blocks: Vec<_> = (own.start.max(record.cut)..own.certified)
        .map(read)
        .collect();
    println!(
        "cut {}, certified end {}, {} written journal blocks between them",
        record.cut,
        own.certified,
        blocks.len()
    );
    let fill = |record: &SuffixRecord| match record {
        SuffixRecord::Insert(new) | SuffixRecord::Replace { new, .. } => new.key == filled,
        SuffixRecord::Remove { .. } | SuffixRecord::Move(_) | SuffixRecord::Short { .. } => false,
    };
    let both = |(_, records): &&(u64, Vec<SuffixRecord>)| {
        records.iter().any(fill) && records.contains(&removal)
    };
    let block = blocks.iter().find(both).map(|(lsn, _)| *lsn);
    block.unwrap_or_else(|| panic!("one block holds both late changes: {blocks:?}"))
}

/// Returns [`late_tenure`]'s observations and the next tenure's check of every key against the acknowledged
/// changes. `between` runs over the volume after the first tenure's end and ahead of the next tenure's start.
fn rolled_behind_a_late_pass(
    late: LatePass,
    between: impl FnOnce(&RolledLate, &(Shared, Media)),
) -> (RolledLate, Result<(), String>) {
    use crate::host::serve::tests::warm_volume_holding;
    crate::host::serve::tests::inline(|| {
        let beyond = 2 * super::step_tests::wide().margin + 1;
        let mut volume = match late {
            LatePass::PublishedAtTheBound => {
                let (store, media, _) =
                    warm_volume_holding((0, beyond), false, |replace, _| vec![replace]);
                (store, media)
            }
            _ => warm_volume_certified(0),
        };
        let (mut held, mut keys) = (warm_objects(), [5, 1, 6, 2]);
        if late == LatePass::Unpublished {
            (_, volume) = late_tenure(LatePass::Published, volume, &mut held, keys);
            keys = [7, 3, 8, 4];
        }
        let (rolled, volume) = late_tenure(late, volume, &mut held, keys);
        between(&rolled, &volume);
        let (mut choices, mut reached) = (Choices::of(7), Reached::default());
        let next = cycle(volume, &mut held, &mut choices, &mut reached).map(drop);
        (rolled, next)
    })
}

/// After a roll ends at its deadline, the next roll takes the earlier pass's checkpoint when the record names it.
/// The tenure then starts one pass and holds one stage slot, and the next tenure serves each change that this
/// tenure acknowledged. Behind a request's try, the record names that try's checkpoint and the tenure's own suffix,
/// and one written block above the cut holds together the FILL and the INVALIDATE that the tenure acknowledged
/// behind the deadline.
#[test]
fn a_roll_behind_a_try_that_ended_at_its_deadline_takes_the_checkpoint_of_that_try() {
    let unfilled = FillPublishError::History(SuffixShort::Room);
    use InvalidateError::History as Kept;
    let [captures, takes] = [true, false].map(|publish| ExitKind::Roll { publish });
    let margin = super::step_tests::wide().margin;
    let late_resume = Some((Resume::Deadline, true));
    let (taken, kept) = (Some(Ok(())), Some(Ok(true)));
    for late in [
        LatePass::Published,
        LatePass::PublishedAtTheBound,
        LatePass::StandingAtTheBound,
        LatePass::Unpublished,
        LatePass::Requested,
    ] {
        let (rolled, next) = rolled_behind_a_late_pass(late, |rolled, volume| {
            if late == LatePass::Requested {
                block_of_the_late_changes(rolled, volume);
            }
        });
        let (kinds, resumed, passes, window, suffixed) = match late {
            LatePass::Published => (vec![captures, takes], late_resume, 1, (taken, kept), true),
            LatePass::PublishedAtTheBound => {
                let refused = (Some(Err(unfilled)), Some(Err(Kept)));
                (vec![captures, takes], late_resume, 1, refused, false)
            }
            LatePass::StandingAtTheBound => (vec![takes], None, 0, (None, None), true),
            LatePass::Unpublished => {
                let kinds = vec![captures, captures, takes];
                (kinds, late_resume, 2, (taken, kept), true)
            }
            LatePass::Requested => {
                let kinds = vec![ExitKind::Restart, takes];
                (kinds, late_resume, 1, (taken, kept), true)
            }
        };
        assert_eq!(rolled.resumed, resumed, "{late:?}: the first resume");
        assert_eq!(rolled.kinds, kinds, "{late:?}: the rolls");
        let stages = rolled.stages_from_first_exit.len();
        assert_eq!(stages, passes, "{late:?}: the passes, a slot each");
        assert_eq!(rolled.window, window, "{late:?}: the window");
        assert_eq!(rolled.suffixed, suffixed, "{late:?}: the record's suffix");
        assert_eq!(rolled.exit, Exit::Rerun(crate::host::Rerun::Planned));
        assert_eq!(next, Ok(()), "{late:?}: the next tenure");
        let above = rolled.above.as_slice();
        let reach = crate::storage::warm_sim::region() / 2;
        let stands = |start: usize| above.get(start).is_some_and(|&above| above <= reach);
        match late {
            LatePass::PublishedAtTheBound => assert!(
                !stands(0) && above.get(1) == Some(&0),
                "the publication the suffix asked lies beyond half the region, {reach} blocks, and the roll's own \
                 cuts at the bound: {above:?}"
            ),
            LatePass::StandingAtTheBound => assert!(
                (1..=margin + 1).contains(&above[0]),
                "the publication the suffix asked cuts at most the margin of {margin} below a capacity one \
                 block below the bound: {above:?}"
            ),
            LatePass::Requested => assert!(
                stands(1) && above[1] > 0,
                "the roll starts the window's changes above the cut of the request's pass: {above:?}"
            ),
            LatePass::Published | LatePass::Unpublished => {}
        }
        if late == LatePass::Unpublished {
            let late_pass = rolled.stages_from_first_exit.first().map(|stage| stage.0);
            assert_eq!(rolled.capture_named_at_start, late_pass, "the premise");
        }
    }
}

/// Starts `volume` once and settles a bring-up that ends short of `Live`. Returns the settled cause and the
/// fallback, or `None` for a start that reached `Live`.
fn refused_load((store, media): &(Shared, Media)) -> Option<(String, Fell)> {
    use crate::host::recover_tests::{Identity, own_holds};
    let link = crate::host::link::Link::default();
    let over = ((store.clone(), media.clone()), own_holds());
    staged_unsettled_as(Identity::owner(), over, &link, |staged| {
        let settled = staged.err()?.settled(&link, store);
        Some((settled.cause.to_string(), settled.fallback))
    })
}

/// The control zeroes a certified block at rest, a loss that an honest device does not cause. The block holds both
/// changes behind the deadline, the FILL of object 6 and the INVALIDATE of object 2, so both are lost at once. The
/// load refuses the block as a stale write and the settlement drops the whole checkpoint, so the next tenure opens
/// cold. The first mismatch of its check is object 3, the first key it should hold: that key is neither of the two
/// late changes, and the control does not tell the loss of one from the other's.
#[test]
fn control_a_lost_block_of_the_resumed_tenure_s_journal_fails_the_next_tenure_s_check() {
    use super::step_tests::power_cut_tests::{copied_media, copied_store};
    use crate::storage::{IO_UNIT, warm_sim::block_unit};
    let (_, next) = rolled_behind_a_late_pass(LatePass::Requested, |rolled, volume| {
        let lost = block_of_the_late_changes(rolled, volume);
        let intact = (copied_store(&volume.0), copied_media(&volume.1));
        assert_eq!(refused_load(&intact), None, "no block is lost");
        let at = block_unit(lost) as usize * IO_UNIT;
        volume.1.borrow_mut()[at..at + IO_UNIT].fill(0);
        let refused = refused_load(volume);
        let (cause, fell) = refused.expect("the load of the lost block ends short of Live");
        assert_eq!(cause, "LoadRefusal::StaleWrite cause=Saved");
        assert!(matches!(fell, Fell::Back(Fallback::Dropped(_))), "{fell:?}");
    });
    let mismatch = next.expect_err("the next tenure's check fails");
    assert!(
        mismatch.starts_with("object 3: served None, held Some("),
        "{mismatch}"
    );
}

/// A certify the store refuses as unavailable resumes the tenure in place: admission reopens, `E` and the sessions
/// are unchanged, and the due roll starts again and ends the tenure.
#[test]
fn a_certify_lost_to_a_store_outage_resumes_in_place_and_the_roll_runs_again() {
    RESUMED.with(|cell| cell.set(None));
    let (armed, resumed) = (Cell::new(false), Cell::new(false));
    let (attempts, sessions) = (Cell::new(None), Cell::new(None));
    let exit = rolled_tenure(|duties, owner, store, _| {
        let epochs = [0, 1].map(|peer| owner.session_epoch(PeerId(peer)));
        if !duties.roll_active() && !armed.get() {
            attempts.set(Some(shard_record(store).attempts));
            sessions.set(Some(epochs));
        }
        if !armed.get() && duties.roll_sealed() {
            store.schedule(Arm::Unavailable);
            armed.set(true);
        }
        if armed.get() && !resumed.get() && !duties.roll_active() {
            resumed.set(true);
            assert_eq!(owner.draining(), None, "admission reopened");
            assert_eq!(
                Some(shard_record(store).attempts),
                attempts.get(),
                "E is unchanged"
            );
            assert!(epochs.iter().any(Option::is_some), "a session is active");
            assert_eq!(Some(epochs), sessions.get(), "every session kept its epoch");
        }
    });
    assert!(resumed.get(), "the outage resumed the roll");
    assert_eq!(RESUMED.with(Cell::get), Some(Resume::Store));
    let again = Some(ExitKind::Roll { publish: false });
    assert_eq!(
        started_kind(),
        again,
        "the roll behind the outage takes the publication of the first try's pass: no change follows its cut"
    );
    assert_eq!(exit, Exit::Rerun(crate::host::Rerun::Planned));
}

/// A suffix step whose one try of the capture mutex finds it held samples no signal, and the duties store none: such
/// a step leaves `roll_due` as it was. Before the roll is due, steps run with the mutex held start no roll; once the
/// roll is active, a step run with the mutex held before the seal leaves the roll and `roll_due` in place, and the
/// roll ends the tenure with `Rerun::Planned`.
#[test]
fn a_step_that_finds_the_capture_mutex_held_starts_no_roll_and_cancels_none() {
    STARTED.with(|cell| cell.set(None));
    let (unsampled, during_roll) = staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = step_duties(&stage, Some(policy_every(NEVER))).rolling(deadline(), 0);
        let storage = stage.storage;
        let (mut unsampled, mut during_roll, mut submitted) = (0_u32, 0_u32, false);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let opened = duties.open() == super::Open::Opened && duties.due.is_some();
                // Each turn of a window runs with the capture mutex held, so a step it submits finds it held.
                let window = opened
                    && match duties.roll_active() {
                        false => unsampled < 2,
                        true => during_roll == 0 && !duties.roll_sealed(),
                    };
                let stepping = duties.stepping;
                let exit = match window {
                    true => storage
                        .with_suffix(|_| duties.turn(owner, now))
                        .expect("the capture mutex"),
                    false => duties.turn(owner, now),
                };
                if submitted && stepping && !duties.stepping {
                    submitted = false;
                    assert_eq!(
                        duties.due, None,
                        "a step that found the mutex held stores no signal"
                    );
                    match duties.roll_active() {
                        false => {
                            unsampled += 1;
                            assert!(!duties.roll_due(), "an unsampled step raised roll_due");
                            assert_eq!(
                                STARTED.with(Cell::get),
                                None,
                                "an unsampled step started a roll"
                            );
                            if unsampled == 2 {
                                duties.roll_due = true;
                            }
                        }
                        true => {
                            during_roll += 1;
                            assert!(duties.roll_due(), "an unsampled step cleared roll_due");
                        }
                    }
                }
                submitted |= window && !stepping && duties.stepping;
                set_clock(storage, &[Some(nanos(now))]);
                exit
            },
        );
        assert_eq!(served.exit, Exit::Rerun(crate::host::Rerun::Planned));
        (unsampled, during_roll)
    });
    assert_eq!(
        unsampled, 2,
        "two steps ran with the mutex held before the roll was due"
    );
    assert_eq!(
        during_roll, 1,
        "a step ran with the mutex held during the roll"
    );
    assert!(STARTED.with(Cell::get).is_some(), "the roll started");
}

/// A bound roll, raised by a placement refusal planted before the tenure's first Publish, whose first turn in `Sealed`
/// runs with the capture mutex held: returns each check
/// of [`BusySeal`] that failed, a failure where that turn's one try of the mutex, the roll's read of the log's
/// position, raised the pool's count of lost tries by another number than one, and a failure when the tenure ends
/// otherwise than `Rerun::Planned`.
fn roll_under_a_busy_seal() -> Vec<String> {
    let mut busy = BusySeal::default();
    let mut lost = None;
    let exit = staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = step_duties(&stage, Some(policy_every(NEVER))).rolling(deadline(), 0);
        let storage = stage.storage;
        let (mut turn, mut planted) = (0_u32, false);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                turn += 1;
                assert!(turn < 20_000, "the roll stalled");
                set_clock(storage, &[Some(nanos(now))]);
                if duties.open() == super::Open::Opened && !planted {
                    planted = Trigger::Early.plant(&mut duties);
                }
                let held = busy.holds(duties.roll_sealed());
                let exit = match held {
                    true => {
                        let before = storage.capture_lost();
                        let exit = storage
                            .with_suffix(|_| duties.turn(owner, now))
                            .expect("the capture mutex");
                        lost = Some(storage.capture_lost() - before);
                        exit
                    }
                    false => duties.turn(owner, now),
                };
                busy.after(held, duties.roll_seal_asked());
                exit
            },
        );
        served.exit
    });
    let mut failures = busy.failures();
    if lost != Some(1) {
        failures.push(format!(
            "the held turn's lost tries in the pool's count: {lost:?}"
        ));
    }
    if exit != Exit::Rerun(crate::host::Rerun::Planned) {
        failures.push(format!("the roll ended {exit:?}"));
    }
    failures
}

/// FP-HAND-06 under a busy capture mutex: a bound roll whose seal, asked on its first turn in `Sealed`, finds the
/// capture mutex held keeps that seal asked, a later turn admits it, and the roll ends the tenure with
/// `Rerun::Planned`. The held turn's one lost try stands in the pool's count.
#[test]
fn a_roll_s_seal_that_finds_the_capture_mutex_held_is_admitted_on_a_later_turn() {
    let failures = roll_under_a_busy_seal();
    assert!(failures.is_empty(), "{failures:#?}");
}

/// The control: a driver that drops a seal whose try of the capture mutex found it held fails the check.
#[test]
fn control_a_dropped_seal_under_a_busy_capture_mutex_fails_the_roll_s_check() {
    let failures = with_plant(Plant::SealDroppedWhenBusy, roll_under_a_busy_seal);
    assert!(
        failures
            .iter()
            .any(|failure| failure.starts_with("the seal was dropped")),
        "{failures:#?}"
    );
}

/// A roll's certify that commits while the watermark log fails to record the raised mark withdraws the store client,
/// and the turn that adopts the certify's completion ends the incarnation with `Rerun::Withdrawn`, as a suffix
/// step's adoption does.
#[test]
fn a_certify_that_withdraws_the_client_ends_the_incarnation_at_its_adoption() {
    use crate::host::lane::Lane;
    use crate::host::{HostGate, Rerun};
    use crate::storage::EngineBudget;
    use crate::storage::store::Client;
    use crate::storage::store::sim::MemLog;
    use std::num::NonZeroU64;
    let (exit, adopted, exited) = staged_over(warm_volume_certified(0), |mut stage| {
        let log = MemLog::default();
        let fails = log.fail.clone();
        let client = Client::open(stage.store.clone(), log).unwrap();
        let periods =
            super::tests::periods().with_step(NonZeroU64::new(super::step_tests::STEP_US).unwrap());
        let duties = super::Duties::new(
            (
                &HostGate::qualified(),
                crate::failover::reconcile::StandbyGate::qualified(),
            ),
            Lane::inline(client, stage.storage),
            super::tests::records(),
            None,
            super::step_tests::wide(),
            periods,
        );
        let mut duties = (duties.capturing(policy_every(NEVER), EngineBudget::unlimited()))
            .unwrap()
            .rolling(deadline(), 0);
        let storage = stage.storage;
        let (mut raised, mut armed, mut submitted) = (false, false, false);
        let (mut turn, mut adopted, mut exited) = (0_u64, None, None);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                turn += 1;
                if duties.open() == super::Open::Opened && !raised {
                    (duties.roll_due, raised) = (true, true);
                }
                // From `Sealed` the next shard-record write is the certify; the log fails to record its mark.
                if !armed && duties.roll_sealed() && !duties.stepping {
                    fails.set(true);
                    armed = true;
                }
                let stepping = duties.stepping;
                let exit = duties.turn(owner, now);
                set_clock(storage, &[Some(nanos(now))]);
                if armed && !stepping && duties.stepping {
                    submitted = true;
                }
                if submitted && stepping && !duties.stepping && adopted.is_none() {
                    adopted = Some(turn);
                }
                if exit.is_some() && exited.is_none() {
                    exited = Some(turn);
                }
                exit
            },
        );
        (served.exit, adopted, exited)
    });
    assert_eq!(exit, Exit::Rerun(Rerun::Withdrawn));
    let adopted = adopted.expect("the certify went out and its completion was adopted");
    assert_eq!(
        exited,
        Some(adopted),
        "the adopting turn ends the incarnation"
    );
}

/// A roll whose owner withdraws with `Cause::Unheld` after the roll stopped mutations and before its certify went out
/// submits no certify: the shard record takes no commit after the withdrawal while the owner keeps polling for three
/// view periods.
#[test]
fn a_roll_whose_owner_withdrew_submits_no_certify() {
    use crate::failover::serving::Event;
    use crate::host::duties::tests::TEST_VIEW_US as VIEW_US;
    use crate::storage::store::Key;
    use crate::storage::store_tests::shard;
    let (withdrawn, after) = staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = step_duties(&stage, Some(policy_every(NEVER))).rolling(deadline(), 0);
        let storage = stage.storage;
        let shared = stage.store.clone();
        let commits = || shared.0.borrow().commit_count(&Key::Shard(shard()));
        let (mut raised, mut withdrawn, mut certifies) = (false, None, 0_u32);
        let ended = Cell::new(false);
        stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                if duties.open() == super::Open::Opened && !raised {
                    (duties.roll_due, raised) = (true, true);
                }
                let stepping = duties.stepping;
                let exit = duties.turn(owner, now);
                set_clock(storage, &[Some(nanos(now))]);
                match withdrawn {
                    None => {
                        let stopped = owner.draining() == Some(crate::net::DrainStage::Mutations);
                        if duties.roll_active() && stopped && duties.lane.outstanding() == 0 {
                            owner.authority_event(Event::Withdraw(Cause::Unheld), now);
                            withdrawn = Some((now, commits()));
                        }
                    }
                    Some((at, _)) => {
                        certifies += u32::from(!stepping && duties.stepping);
                        ended.set(now >= at + 3 * VIEW_US);
                    }
                }
                exit
            },
        );
        let (_, at_withdrawal) = withdrawn.expect("the roll stopped mutations");
        (certifies, commits() - at_withdrawal)
    });
    assert_eq!(withdrawn, 0, "certifies submitted after the withdrawal");
    assert_eq!(after, 0, "the shard record's commits after the withdrawal");
}

/// A roll whose tenure answers one GET of a warm object in each drain stage: once the owner reports a stage, the
/// client sends the GET, and the duties' turns wait until the client has its answer, so the roll stays in that
/// stage. Each GET returns the warm object's bytes, the stage holds until the answer arrives, and the roll then
/// ends the tenure with `Rerun::Planned`. Returns each check that failed.
fn hits_through_the_roll() -> Vec<String> {
    use crate::net::{DrainStage, Outcome as Fetched, RequestId, SessionState};
    use std::cell::RefCell;
    use std::sync::atomic::Ordering;

    let failures = RefCell::new(Vec::<String>::new());
    let reported = Cell::new(None::<DrainStage>);
    let pending = RefCell::new(None::<(DrainStage, RequestId, Vec<u8>)>);
    let witnessed = RefCell::new(Vec::<DrainStage>::new());
    let exit = staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = step_duties(&stage, Some(policy_every(NEVER))).rolling(deadline(), 0);
        let storage = stage.storage;
        let mut raised = false;
        let (served, _) = stage.serve_until(
            |rounds, _, stop| {
                let mut pending = pending.borrow_mut();
                let active = rounds.client.borrow().state() == SessionState::Active;
                if let Some(drained) = reported.get()
                    && active
                    && pending.is_none()
                    && !witnessed.borrow().contains(&drained)
                {
                    *pending = Some((drained, rounds.get(1), Vec::new()));
                }
                if let Some((drained, id, bytes)) = pending.as_mut()
                    && let Some(outcome) = rounds.fetched(*id, bytes)
                {
                    let warm = super::capture_tests::replaced(1);
                    if outcome != Fetched::Complete || *bytes != warm {
                        let failure = format!(
                            "FP-HAND-05: {drained:?}: the GET ended {outcome:?}, {bytes:?}"
                        );
                        failures.borrow_mut().push(failure);
                        stop.store(true, Ordering::Release);
                    }
                    if reported.get() != Some(*drained) {
                        let failure = format!("{drained:?}: answered in {:?}", reported.get());
                        failures.borrow_mut().push(failure);
                    }
                    witnessed.borrow_mut().push(*drained);
                    *pending = None;
                }
            },
            |owner, now| {
                set_clock(storage, &[Some(nanos(now))]);
                if pending.borrow().is_some() {
                    return None;
                }
                if duties.open() == super::Open::Opened && !raised {
                    (duties.roll_due, raised) = (true, true);
                }
                let exit = duties.turn(owner, now);
                reported.set(owner.draining());
                exit
            },
        );
        served.exit
    });
    let mut failures = failures.into_inner();
    let witnessed = witnessed.into_inner();
    if witnessed != [DrainStage::Fills, DrainStage::Mutations] {
        failures.push(format!("GETs answered in {witnessed:?}"));
    }
    if exit != Exit::Rerun(crate::host::Rerun::Planned) {
        failures.push(format!("the tenure ended {exit:?}"));
    }
    failures
}

#[test]
fn a_roll_serves_a_get_in_each_drain_stage() {
    let failures = hits_through_the_roll();
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn control_a_drain_that_refuses_hits_fails_the_roll_s_get_test() {
    use crate::net::owner_drain_tests::{Plant, with_plant};
    let failures = with_plant(Plant::HitsRefused, hits_through_the_roll);
    assert!(
        failures
            .iter()
            .any(|failure| failure.starts_with("FP-HAND-05: Fills: the GET ended")),
        "{failures:#?}"
    );
}

/// A roll whose workload holds wire-style INVALIDATEs: before the roll and in its stage 1 the tenure holds one
/// interval entry every other turn, alternating between two coverage pages. Each entry the duties acknowledge is
/// acknowledged on a turn after a page commit later than its hold, with the stored page covering it, and no entry is
/// acknowledged once mutations stopped. Some entry is acknowledged in stage 1, some entry is still held when
/// mutations stop and stays unacknowledged, and the roll ends the tenure with `Rerun::Planned`. After the restart the
/// next tenure's coverage refuses a FILL of every acknowledged entry's versions. With `lost`, the first page write of
/// stage 1 is acknowledged by the store and never applied. Returns each check that failed.
fn held_invalidates_through_the_roll(lost: bool) -> Vec<String> {
    use super::cover_tests::{
        On, Paged, commits, entry, hold, key_on, pages, refused, stored_covers,
    };
    use super::step_tests::{STEP_US, step_duties_on};
    use crate::net::DrainStage;
    use crate::storage::page_coverage::Entry;
    use std::sync::atomic::Ordering;

    let mut failures = Vec::new();
    let mut acked = Vec::<Entry>::new();
    let (mut dropped, mut in_fills) = (0_usize, 0_usize);
    let (exit, volume) = staged_over(warm_volume_certified(0), |mut stage| {
        let store = stage.store.clone();
        let paged = Paged::over(&store);
        let policy = Some(policy_every(NEVER));
        let mut duties =
            step_duties_on(&stage, paged.clone(), policy, STEP_US).rolling(deadline(), 0);
        let storage = stage.storage;
        let mut held: Vec<(u16, Entry, usize)> = Vec::new();
        let (mut turn, mut raised, mut armed) = (0_u64, false, false);
        let mut reported = None::<DrainStage>;
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                turn += 1;
                set_clock(storage, &[Some(nanos(now))]);
                let opened = duties.open() == super::Open::Opened;
                if opened && !raised {
                    (duties.roll_due, raised) = (true, true);
                }
                if opened && reported != Some(DrainStage::Mutations) && turn % 2 == 0 {
                    let pages = pages(owner);
                    let page = [0, pages.get() - 1][held.len() % 2];
                    let entry = entry(key_on(page, pages, held.len()));
                    hold(owner, entry);
                    held.push((page, entry, commits(&store, page)));
                    if lost && !armed && reported == Some(DrainStage::Fills) {
                        paged.fault(On::PageWrite, Arm::LostWrite);
                        armed = true;
                    }
                }
                let before = owner.held_invalidations();
                let exit = duties.turn(owner, now);
                let drained = owner.draining();
                if reported != Some(DrainStage::Mutations) && drained == Some(DrainStage::Mutations) {
                    dropped = before - duties.acknowledged().len();
                }
                for acknowledged in duties.acknowledged() {
                    let Some((page, _, was)) = held.iter().find(|(_, entry, _)| entry == acknowledged)
                    else {
                        failures.push(format!("an entry never held was acknowledged: {acknowledged:?}"));
                        continue;
                    };
                    if commits(&store, *page) <= *was || !stored_covers(&store, *page, *acknowledged) {
                        failures.push(format!(
                            "ACK-ON-COMMIT: an entry on page {page} was acknowledged with no durable coverage"
                        ));
                    }
                    if reported == Some(DrainStage::Mutations) {
                        failures.push(format!("an entry on page {page} was acknowledged after the stop of mutations"));
                    }
                    in_fills += usize::from(reported == Some(DrainStage::Fills));
                    acked.push(*acknowledged);
                }
                reported = drained;
                exit
            },
        );
        (served.exit, (store, stage.media.clone()))
    });
    if in_fills == 0 || dropped == 0 {
        failures.push(format!(
            "{in_fills} entries acknowledged in stage 1, {dropped} held at the stop of mutations"
        ));
    }
    if exit != Exit::Rerun(crate::host::Rerun::Planned) {
        failures.push(format!("the tenure ended {exit:?}"));
    }
    let covered = staged_over(volume, |mut stage| {
        let covered = Cell::new(None);
        let _ = stage.serve_until(
            |_, _, stop| {
                if covered.get().is_some() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, _| {
                if covered.get().is_none() && owner.coverage_mut().is_some() {
                    let refusing = acked.iter().filter(|(key, _)| refused(owner, key));
                    covered.set(Some(refusing.count()));
                }
                None
            },
        );
        covered.get()
    });
    if covered != Some(acked.len()) {
        failures.push(format!(
            "the next tenure refuses {covered:?} of {} acknowledged entries",
            acked.len()
        ));
    }
    failures
}

#[test]
fn a_held_invalidate_in_a_roll_is_acknowledged_only_after_its_page_commit() {
    let failures = held_invalidates_through_the_roll(false);
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn control_a_lost_page_write_acknowledges_a_held_invalidate_with_no_coverage() {
    let failures = held_invalidates_through_the_roll(true);
    assert!(
        failures
            .iter()
            .any(|failure| failure.starts_with("ACK-ON-COMMIT:")),
        "{failures:#?}"
    );
}

/// ROLL-START, one condition at a time. On a turn at which a due roll starts, the start check holds; it fails while
/// `roll_due` is clear, while the latest view read no volume record or no shard record of the tenure, while the
/// viewed record names no standby, leaves `E` or `g` no room for the restart's bump or holds no suffix of the
/// tenure, while the open stands before `Opened`, while the duties hold no capture policy or their pass is running,
/// one microsecond before the roll's retry time, while the viewed record holds the tenure's own suffix on a log that
/// stayed closed since its open with every predecessor suffix certified, and once the authority has left `Serving`.
/// It holds at the retry time, with each condition restored, and on that closed log for a record that holds no
/// suffix of the tenure. On the turn after the authority leaves `Serving` for a cause other than the planned one,
/// with the roll due and its view in place, the driver starts no machine, activates no roll and begins no drain
/// stage.
#[test]
fn a_due_roll_starts_only_while_every_start_condition_holds() {
    use crate::failover::records::{ATTEMPTS_MAX, Ancestry};
    use crate::failover::serving::Event;
    use crate::net::ownership::ShardGeneration;

    let checked = Cell::new(false);
    let exit = staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = step_duties(&stage, Some(policy_every(NEVER))).rolling(deadline(), 0);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                // The first turn at which a due roll would start: the view shows the suffix the open reserved.
                let mut roll = duties.rolling.take().expect("rolling duties");
                duties.roll_due = true;
                let viewed = roll.viewed;
                let Some(viewed) = viewed.filter(|_| duties.roll_starts(&roll, owner, now)) else {
                    duties.roll_due = false;
                    duties.rolling = Some(roll);
                    return duties.turn(owner, now);
                };
                checked.set(true);
                assert!(roll.volume_read && duties.open() == super::Open::Opened);

                duties.roll_due = false;
                assert!(!duties.roll_starts(&roll, owner, now), "roll_due is clear");
                duties.roll_due = true;

                roll.volume_read = false;
                assert!(
                    !duties.roll_starts(&roll, owner, now),
                    "no volume record read"
                );
                roll.volume_read = true;

                let last_generation = ShardGeneration::new(u64::from(u32::MAX)).unwrap();
                let records = [
                    (
                        "no standby",
                        ShardRecord {
                            standby: None,
                            ..viewed
                        },
                    ),
                    (
                        "E at its last value",
                        ShardRecord {
                            attempts: ATTEMPTS_MAX,
                            ..viewed
                        },
                    ),
                    (
                        "E one below its last value",
                        ShardRecord {
                            attempts: ATTEMPTS_MAX - 1,
                            ..viewed
                        },
                    ),
                    (
                        "g at its last value",
                        ShardRecord {
                            generation: last_generation,
                            ..viewed
                        },
                    ),
                    (
                        "no suffix of the tenure",
                        ShardRecord {
                            ancestry: Ancestry::default(),
                            ..viewed
                        },
                    ),
                ];
                for (case, record) in records {
                    roll.viewed = Some(record);
                    assert!(!duties.roll_starts(&roll, owner, now), "{case}");
                }
                roll.viewed = Some(ShardRecord {
                    attempts: ATTEMPTS_MAX - 2,
                    ..viewed
                });
                assert!(
                    duties.roll_starts(&roll, owner, now),
                    "E two below its last value"
                );
                roll.viewed = None;
                assert!(
                    !duties.roll_starts(&roll, owner, now),
                    "no view of the tenure"
                );
                roll.viewed = Some(viewed);

                duties.open = super::Open::Opening;
                assert!(
                    !duties.roll_starts(&roll, owner, now),
                    "the open stands before Opened"
                );
                duties.open = super::Open::Opened;

                let capture = duties.capture.take();
                assert!(!duties.roll_starts(&roll, owner, now), "no capture policy");
                duties.capture = capture;

                let counts = duties.capture.as_mut().expect("a capture policy");
                let idle = std::mem::replace(&mut counts.pass, Pass::Finishing { counter: 1 });
                assert!(matches!(idle, Pass::Idle), "the fixture's pass is idle");
                assert!(!duties.roll_starts(&roll, owner, now), "a pass is running");
                duties.capture.as_mut().expect("a capture policy").pass = idle;

                assert!(
                    duties.roll_starts(&roll, owner, now),
                    "every condition is restored"
                );
                let retry = std::mem::replace(&mut roll.start_at, now + 1);
                assert!(
                    !duties.roll_starts(&roll, owner, now),
                    "before the retry time"
                );
                roll.start_at = now;
                assert!(duties.roll_starts(&roll, owner, now), "at the retry time");
                roll.start_at = retry;

                // A log that stayed closed since its open, with every predecessor suffix certified, rolls over a
                // record that holds no suffix of the tenure and not over one that holds its own suffix.
                duties.open_again = true;
                assert!(
                    !duties.roll_starts(&roll, owner, now),
                    "an own suffix on a log that stayed closed"
                );
                roll.viewed = Some(ShardRecord {
                    ancestry: Ancestry::default(),
                    ..viewed
                });
                assert!(
                    duties.roll_starts(&roll, owner, now),
                    "no own suffix on a log that stayed closed"
                );
                roll.viewed = Some(viewed);
                duties.open_again = false;
                assert!(
                    duties.roll_starts(&roll, owner, now),
                    "the open log is restored"
                );

                owner.authority_event(Event::Withdraw(Cause::Regression), now);
                assert_ne!(owner.authority_report().state, State::Serving);
                assert!(
                    !duties.roll_starts(&roll, owner, now),
                    "the authority left Serving"
                );
                // The driver's entry point reads the same check: with the roll due and the view restored, the turn
                // after the withdrawal starts no machine and begins no drain stage.
                assert!(duties.roll_due && roll.viewed.is_some());
                assert_eq!(owner.draining(), None, "a drain stage before the turn");
                reset();
                duties.rolling = Some(roll);
                let exit = duties.turn(owner, now);
                assert_eq!(starts(), 0, "a roll started after the withdrawal");
                assert!(!duties.roll_active(), "a roll runs after the withdrawal");
                assert_eq!(
                    owner.draining(),
                    None,
                    "a drain stage began after the withdrawal"
                );
                exit
            },
        );
        served.exit
    });
    assert!(
        checked.get(),
        "the tenure reached a turn at which a due roll starts"
    );
    assert_eq!(exit, Exit::Rerun(crate::host::Rerun::Withdrawn));
}

#[test]
fn a_due_roll_over_a_record_with_no_standby_waits_for_a_composition_and_for_the_least_period() {
    use crate::failover::records::Ancestry;

    let (first, checked) = (Cell::new(None::<u64>), Cell::new(false));
    let exit = staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = step_duties(&stage, Some(policy_every(NEVER))).rolling(deadline(), 0);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                first.set(first.get().or(Some(now)));
                if checked.get() {
                    return duties.turn(owner, now);
                }
                let mut roll = duties.rolling.take().expect("rolling duties");
                duties.roll_due = true;
                let viewed = roll.viewed;
                let Some(viewed) = viewed.filter(|_| duties.roll_starts(&roll, owner, now)) else {
                    duties.roll_due = false;
                    duties.rolling = Some(roll);
                    return duties.turn(owner, now);
                };
                checked.set(true);
                assert!(viewed.standby.is_some() && viewed.reach == Reach::Shared);
                assert_eq!(duties.open_from, first.get(), "the open began");
                let age = now - first.get().expect("a first turn");

                roll.least_us = u64::MAX;
                assert!(
                    duties.roll_starts(&roll, owner, now),
                    "a named standby, inside the least period and with no composition"
                );
                for reach in [Reach::Shared, Reach::Instance, Reach::Attached] {
                    let single = ShardRecord {
                        reach,
                        standby: None,
                        ..viewed
                    };
                    let closed = ShardRecord {
                        ancestry: Ancestry::default(),
                        ..single
                    };
                    let composing = duties.composing.take();
                    (roll.viewed, roll.least_us) = (Some(single), 0);
                    assert!(
                        !duties.roll_starts(&roll, owner, now),
                        "{reach:?}: no composition of the next start"
                    );
                    duties.composing = composing.or_else(|| Some(hosted()));
                    assert!(duties.roll_starts(&roll, owner, now), "{reach:?}");
                    roll.least_us = age + 1;
                    assert!(
                        !duties.roll_starts(&roll, owner, now),
                        "{reach:?}: inside the least period"
                    );
                    roll.least_us = age;
                    assert!(
                        duties.roll_starts(&roll, owner, now),
                        "{reach:?}: at the least period's end"
                    );

                    duties.open_again = true;
                    roll.viewed = Some(closed);
                    assert!(
                        duties.roll_starts(&roll, owner, now),
                        "{reach:?}: a closed log at the least period's end"
                    );
                    roll.least_us = age + 1;
                    assert!(
                        !duties.roll_starts(&roll, owner, now),
                        "{reach:?}: a closed log inside the least period"
                    );
                    duties.open_again = false;
                }
                (roll.viewed, roll.least_us) = (Some(viewed), 0);
                duties.rolling = Some(roll);
                duties.turn(owner, now)
            },
        );
        served.exit
    });
    assert!(checked.get(), "the tenure reached a due roll's start");
    assert_eq!(exit, Exit::Rerun(crate::host::Rerun::Planned));
}

/// A way the duties' read fails to reconcile with the view a due roll would start from.
#[derive(Debug, Clone, Copy)]
enum Unreconciled {
    /// The view names an older cut than the read.
    OlderCut,
    /// The view names no checkpoint, as one read before the read's Publish named it.
    NoCheckpoint,
    /// The view names an older checkpoint than the read at the read's cut, as one read before a Publish over an idle
    /// suffix.
    OlderCheckpoint,
    /// The duties hold no read, as after a store refusal.
    NoRead,
    /// A Confirm that settles the set is owed.
    Settling,
}

/// Serves a warm tenure to the first turn at which a due roll starts, then applies each of `cases` there in turn:
/// the start check fails, and the driver's entry point starts no machine, activates no roll and begins no drain
/// stage. With each case undone the check holds again, and the roll ends the tenure with `Rerun::Planned`.
fn due_roll_unreconciled(cases: &[Unreconciled]) {
    reset();
    let checked = Cell::new(false);
    let exit = staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = step_duties(&stage, Some(policy_every(NEVER))).rolling(deadline(), 0);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                if checked.get() {
                    return duties.turn(owner, now);
                }
                let mut roll = duties.rolling.take().expect("rolling duties");
                duties.roll_due = true;
                let viewed = roll.viewed;
                let Some(viewed) = viewed.filter(|_| duties.roll_starts(&roll, owner, now)) else {
                    duties.roll_due = false;
                    duties.rolling = Some(roll);
                    return duties.turn(owner, now);
                };
                checked.set(true);
                let held = (duties.read.as_ref()).map(|read| *read.value());
                let held = held.expect("a due roll starts over a read");
                assert_eq!((held.checkpoint, held.cut), (viewed.checkpoint, viewed.cut));
                assert!(viewed.checkpoint.is_some() && viewed.cut > 0);
                for &case in cases {
                    let read = duties.read.take();
                    let settling = duties.settling;
                    roll.viewed = Some(viewed);
                    match case {
                        Unreconciled::OlderCut => {
                            roll.viewed = Some(ShardRecord {
                                cut: viewed.cut - 1,
                                ..viewed
                            });
                            duties.read = read.clone();
                        }
                        Unreconciled::NoCheckpoint => {
                            roll.viewed = Some(ShardRecord {
                                checkpoint: None,
                                cut: 0,
                                ..viewed
                            });
                            duties.read = read.clone();
                        }
                        Unreconciled::OlderCheckpoint => {
                            roll.viewed = Some(ShardRecord {
                                checkpoint: viewed.checkpoint.map(|named| NamedCheckpoint {
                                    capture: named.capture.wrapping_sub(1),
                                    ..named
                                }),
                                ..viewed
                            });
                            duties.read = read.clone();
                        }
                        Unreconciled::NoRead => {}
                        Unreconciled::Settling => {
                            duties.read = read.clone();
                            duties.settling = viewed.checkpoint.map(|named| named.slot);
                        }
                    }
                    assert!(!duties.roll_starts(&roll, owner, now), "{case:?}");
                    duties.rolling = Some(roll);
                    assert_eq!(duties.roll(owner, now, &mut || now), None);
                    assert_eq!(starts(), 0, "{case:?}: the driver started a roll");
                    assert!(!duties.roll_active(), "{case:?}: a roll runs");
                    assert_eq!(owner.draining(), None, "{case:?}: a drain stage began");
                    roll = duties.rolling.take().expect("rolling duties");
                    (duties.read, duties.settling) = (read, settling);
                }
                roll.viewed = Some(viewed);
                assert!(
                    duties.roll_starts(&roll, owner, now),
                    "every case is undone"
                );
                duties.rolling = Some(roll);
                duties.turn(owner, now)
            },
        );
        served.exit
    });
    assert!(
        checked.get(),
        "the tenure reached a turn at which a due roll starts"
    );
    assert_eq!(starts(), 1, "the roll started once its read reconciled");
    assert_eq!(exit, Exit::Rerun(crate::host::Rerun::Planned));
}

/// ROLL-START's reconciled read: a due roll starts from no view that names an older checkpoint or cut than the
/// duties' read, the record the roll's certify writes over.
#[test]
fn a_due_roll_over_a_stale_view_starts_no_roll() {
    due_roll_unreconciled(&[
        Unreconciled::OlderCut,
        Unreconciled::NoCheckpoint,
        Unreconciled::OlderCheckpoint,
    ]);
}

/// ROLL-START's reconciled read: a due roll starts no roll while the duties hold no read or owe a Confirm that
/// settles the set.
#[test]
fn a_due_roll_with_no_reconciled_read_starts_no_roll() {
    due_roll_unreconciled(&[Unreconciled::NoRead, Unreconciled::Settling]);
}

/// The read the duties hold as the stored record moves behind their open.
#[derive(Debug, Clone, Copy)]
enum Base {
    /// The record ahead of the move.
    Older,
    /// None, as behind a step's store error.
    Absent,
    /// The moved record, over which the view is judged stale.
    Stored,
}

/// Moves the record of a tenure of the given session under the layout its set was built under.
type Move = fn(&mut ShardRecord, u64, &Layout);

/// What the tenure shows behind its stored record's move.
#[derive(Debug)]
struct Behind {
    /// The open, whether the roll holds the view and whether the duties hold the read they held at the move, on the
    /// turn that adopted the first view behind the move.
    adopted: (super::Open, bool, bool),
    /// The record the duties held on that turn, and the one the move stored, each with its version.
    read: Option<(Version, ShardRecord)>,
    stored: (Version, ShardRecord),
    starts: u32,
    drained: bool,
    exit: Exit,
}

/// Opens a tenure over `volume`, sets its roll due, puts its open at `open` and its read at `base`, and moves the
/// stored record by `moved` to a higher version, all between two views. The tenure serves on for 64 view periods. A
/// cold tenure that `publishes` names its first checkpoint ahead of the move; any other cold tenure names none.
fn moved_behind_the_open(
    volume: (Shared, Media),
    (open, base, publishes): (super::Open, Base, bool),
    moved: Move,
) -> Behind {
    use crate::storage::store::Key;
    use crate::storage::store_tests::{client, shard};
    reset();
    let cold = shard_record(&volume.0).checkpoint.is_none();
    staged_over(volume, |mut stage| {
        let mut duties = step_duties(&stage, Some(policy_every(NEVER))).rolling(deadline(), 0);
        let store = stage.store.clone();
        let (mut held, mut adopted, mut drained) = (None, None, false);
        let mut stored = None;
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                if cold && !publishes {
                    // A cold open owes a publication, whose pass would hold the roll back.
                    duties.capture.as_mut().unwrap().start_at = u64::MAX - 1;
                }
                let exit = duties.turn(owner, now);
                drained |= owner.draining().is_some();
                let Some((at, views, version)) = held else {
                    let named = (duties.read.as_ref())
                        .is_some_and(|read| read.value().checkpoint.is_some());
                    let idle = matches!(duties.capture.as_ref().unwrap().pass, Pass::Idle);
                    if duties.open == super::Open::Opened
                        && duties.viewing.is_none()
                        && !duties.writing
                        && (!publishes || (named && idle))
                    {
                        let (session, layout) = (owner.tenure().get(), duties.layout.unwrap());
                        let key = Key::Shard(shard());
                        super::tests::rewrite::<ShardRecord>(&store, key, |mut record| {
                            moved(&mut record, session, &layout);
                            record
                        });
                        stored = Some(crate::storage::store_tests::stored(&store));
                        match base {
                            Base::Older => assert!(duties.read.is_some(), "premise"),
                            Base::Absent => duties.read = None,
                            Base::Stored => duties.read = client(&store).read(key).ok(),
                        }
                        (duties.open, duties.roll_due, duties.view_at) = (open, true, now);
                        let roll = duties.rolling.as_mut().unwrap();
                        match named {
                            false => {
                                assert!(roll.viewed.is_some(), "premise: an earlier view stands")
                            }
                            // An earlier view that names the read's checkpoint would start the roll by itself.
                            true => roll.viewed = None,
                        }
                        let version = duties.read.as_ref().map(|read| read.version());
                        held = Some((now, duties.views, version));
                    }
                    return exit;
                };
                if adopted.is_none() && duties.views > views && duties.viewing.is_none() {
                    let viewed = duties.rolling.as_ref().unwrap().viewed.is_some();
                    let kept = duties.read.as_ref().map(|read| read.version()) == version;
                    let read = duties.read.as_ref();
                    let read = read.map(|read| (read.version(), *read.value()));
                    adopted = Some(((duties.open, viewed, kept), read));
                }
                ended.set(now >= at + 64 * VIEW_US);
                exit
            },
        );
        let stored = stored.expect("premise: the tenure opened");
        let (adopted, read) = adopted.expect("premise: a view followed the move");
        Behind {
            adopted,
            read,
            stored,
            starts: starts(),
            drained,
            exit: served.exit,
        }
    })
}

/// The first view of a record that the open refuses stops the open and is neither the roll's view nor the duties'
/// read: no roll starts, no drain stage begins, and the tenure serves on.
fn refused_behind_the_open(row: &str, behind: &Behind) {
    assert_eq!(behind.adopted, (super::Open::Stopped, false, true), "{row}");
    assert_eq!((behind.starts, behind.drained), (0, false), "{row}");
    assert_eq!(behind.exit, Exit::Stopped, "{row}: the tenure serves on");
}

/// VIEW-MANIFEST holds each view behind the open as it holds the open's. The tenure's records name no checkpoint, and
/// the later one holds a suffix of the tenure's own session, the one condition of a roll's start that the tenure
/// lacked. Each row refuses it: over an older read, over no read, over a read of the same version, which judges the
/// view stale, and while the open runs again behind a Publish.
#[test]
fn a_later_view_of_a_suffix_under_no_checkpoint_starts_no_roll_and_stops_the_open() {
    use super::Open::{Opened, Opening};
    use crate::failover::records::Ancestry;
    let suffix: Move = |record, session, _| {
        assert_eq!(record.checkpoint, None, "premise");
        let own = Suffix {
            session,
            start: 0,
            certified: 0,
            end: 1,
        };
        record.ancestry = Ancestry::new(&[own]).unwrap();
    };
    for at in [
        (Opened, Base::Older),
        (Opened, Base::Absent),
        (Opened, Base::Stored),
        (Opening, Base::Older),
    ] {
        let behind =
            moved_behind_the_open(super::tests::unnamed_volume(), (at.0, at.1, false), suffix);
        refused_behind_the_open(&format!("{at:?}"), &behind);
    }
}

/// The view's own expression of VIEW-MANIFEST, `manifests`, passes exactly the records that the records' shared
/// classifier, `ShardRecord::manifest_shape`, calls no orphan. One record of each shape is written here by hand: one
/// that names nothing, one that names a checkpoint with a suffix behind it, and one that holds that suffix under no
/// checkpoint.
#[test]
fn the_views_manifest_check_passes_each_shape_but_a_suffix_under_no_checkpoint() {
    use crate::failover::records::{Ancestry, ManifestShape};
    let session = (3 << 32) | 2;
    let empty = ShardRecord {
        attempts: 1,
        ..crate::storage::store_tests::record()
    };
    let suffix = Suffix {
        session,
        start: 0,
        certified: 0,
        end: 1,
    };
    let orphan = ShardRecord {
        ancestry: Ancestry::new(&[suffix]).unwrap(),
        ..empty
    };
    let based = ShardRecord {
        checkpoint: Some(NamedCheckpoint {
            slot: 0,
            session,
            capture: 1,
            units: 1,
        }),
        ..orphan
    };
    for (record, shape, passes) in [
        (empty, ManifestShape::Empty, true),
        (based, ManifestShape::Based, true),
        (orphan, ManifestShape::Orphan, false),
    ] {
        assert_eq!(record.manifest_shape(), shape);
        assert_eq!(super::manifests(&record), passes, "{shape:?}");
    }
}

/// LOAD-BEFORE-CHAIN holds a view behind the open of a tenure whose attach loaded no checkpoint: each suffix of its
/// record is the tenure's own. The tenure has published its first checkpoint, and both rows move its own suffix one
/// block up. The row that leaves that block empty stands, and the record that the move stored becomes the duties'
/// read; the row that puts a predecessor's suffix on it stops the open.
#[test]
fn a_later_view_of_a_predecessors_suffix_stops_the_open_of_a_tenure_that_loaded_no_checkpoint() {
    use super::Open::Opened;
    use crate::failover::records::Ancestry;
    fn above_one_block(record: &mut ShardRecord, session: u64, predecessor: bool) {
        let cut = record.cut;
        let own = record.ancestry.as_slice().last().copied();
        let own = own.expect("premise: the tenure's log is open");
        assert_eq!(own.session, session, "premise: the tenure's own");
        let start = own.start.max(cut + 1);
        let moved = Suffix {
            start,
            certified: own.certified.max(start),
            end: own.end.max(start + 1),
            ..own
        };
        let earlier = Suffix {
            session: session - 2,
            start: cut,
            certified: cut,
            end: cut + 1,
        };
        let chain = [earlier, moved];
        record.ancestry = Ancestry::new(&chain[usize::from(!predecessor)..]).unwrap();
    }
    let at = (Opened, Base::Older, true);
    let stands: Move = |record, session, _| above_one_block(record, session, false);
    let behind = moved_behind_the_open(super::tests::unnamed_volume(), at, stands);
    assert_eq!(behind.adopted.0, Opened, "its own suffix alone: {behind:?}");
    assert_eq!(behind.read, Some(behind.stored), "its own suffix alone");
    let refused: Move = |record, session, _| above_one_block(record, session, true);
    let behind = moved_behind_the_open(super::tests::unnamed_volume(), at, refused);
    refused_behind_the_open("a predecessor's suffix", &behind);
}

/// A view behind the open is held to the layout that the set was built under, as the open's record is: each suffix,
/// the tenure's own, the first predecessor's that the attach loaded and one between two others, ends within the delta
/// region from its start, and a named checkpoint lies in a slot of the layout with units that a slot holds. Each
/// bound has a row at it, over which the due roll starts, and one past it, over which it does not and the open
/// stops. The region's length is written here from the fixture's own figures and read from no function of the
/// product: a prefix of 40 units, less the 9 ahead of the first slot and three slots of three units, leaves 22
/// blocks, so a suffix of 22 blocks fits and one of 23 does not. The rows at a suffix's bound also hold the duties'
/// read, on the first view that they adopt, to the version and the record that the store holds. A checkpoint of
/// another name is judged foreign over a held read, so the rows that move it hold none.
#[test]
fn a_later_view_past_the_bounds_of_the_sets_layout_starts_no_roll_and_stops_the_open() {
    use super::Open::Opened;
    use crate::failover::records::Ancestry;
    /// The chain of `record`, the first predecessor's suffix and the tenure's own, under the fixture's layout.
    fn chain(record: &ShardRecord, session: u64, layout: &Layout) -> [Suffix; 2] {
        assert_eq!(
            (layout.units, layout.slots, layout.slot_units),
            (40, 3, 3),
            "premise: a prefix of 40 units and three slots of three"
        );
        let [earlier, own] = *record.ancestry.as_slice() else {
            panic!("premise: a predecessor's suffix and the tenure's own");
        };
        assert!(
            earlier.session + 2 < session && own.session == session,
            "premise: a session lies between the predecessor's and the tenure's"
        );
        [earlier, own]
    }
    /// `own` as one block behind `end`.
    fn one_behind(own: Suffix, end: u64) -> Suffix {
        Suffix {
            start: end,
            certified: end,
            end: end + 1,
            ..own
        }
    }
    fn own_of(record: &mut ShardRecord, session: u64, layout: &Layout, blocks: u64) {
        let [earlier, own] = chain(record, session, layout);
        let end = own.start + blocks;
        record.ancestry = Ancestry::new(&[earlier, Suffix { end, ..own }]).unwrap();
    }
    fn first_of(record: &mut ShardRecord, session: u64, layout: &Layout, blocks: u64) {
        let [earlier, own] = chain(record, session, layout);
        let end = earlier.start + blocks;
        let chain = [Suffix { end, ..earlier }, one_behind(own, end)];
        record.ancestry = Ancestry::new(&chain).unwrap();
    }
    /// A chain of three sessions: the first predecessor's suffix of one block, a second predecessor's of `blocks`
    /// and the tenure's own of one.
    fn middle_of(record: &mut ShardRecord, session: u64, layout: &Layout, blocks: u64) {
        let [earlier, own] = chain(record, session, layout);
        let first = Suffix {
            end: earlier.start + 1,
            ..earlier
        };
        let start = first.end;
        let middle = Suffix {
            session: earlier.session + 2,
            start,
            certified: start,
            end: start + blocks,
        };
        let chain = [first, middle, one_behind(own, middle.end)];
        record.ancestry = Ancestry::new(&chain).unwrap();
    }
    fn named(record: &mut ShardRecord) -> &mut NamedCheckpoint {
        let named = record.checkpoint.as_mut().expect("premise: a checkpoint");
        // A later capture passes the client's mark of the checkpoint it adopted.
        named.capture += 1;
        named
    }
    // Each row: its name, the duties' read at the move, the move, whether the view fits, and whether the row holds
    // the adopted read to the stored one.
    let rows: [(&str, Base, Move, bool, bool); 13] = [
        (
            "the record as it stands",
            Base::Older,
            |_, _, _| {},
            true,
            false,
        ),
        ("over no read", Base::Absent, |_, _, _| {}, true, false),
        (
            "an own suffix of 22 blocks",
            Base::Older,
            |record, session, layout| own_of(record, session, layout, 22),
            true,
            true,
        ),
        (
            "an own suffix of 23 blocks",
            Base::Older,
            |record, session, layout| own_of(record, session, layout, 23),
            false,
            false,
        ),
        (
            "a first predecessor's suffix of 22 blocks",
            Base::Older,
            |record, session, layout| first_of(record, session, layout, 22),
            true,
            true,
        ),
        (
            "a first predecessor's suffix of 23 blocks",
            Base::Older,
            |record, session, layout| first_of(record, session, layout, 23),
            false,
            false,
        ),
        (
            "a first predecessor's suffix of 23 blocks over no read",
            Base::Absent,
            |record, session, layout| first_of(record, session, layout, 23),
            false,
            false,
        ),
        (
            "a suffix of 22 blocks between two of one block",
            Base::Older,
            |record, session, layout| middle_of(record, session, layout, 22),
            true,
            true,
        ),
        (
            "a suffix of 23 blocks between two of one block",
            Base::Older,
            |record, session, layout| middle_of(record, session, layout, 23),
            false,
            false,
        ),
        (
            "the last slot",
            Base::Absent,
            |record, _, layout| named(record).slot = layout.slots - 1,
            true,
            false,
        ),
        (
            "a slot past the last",
            Base::Absent,
            |record, _, layout| named(record).slot = layout.slots,
            false,
            false,
        ),
        (
            "the units of a whole slot",
            Base::Absent,
            |record, _, layout| named(record).units = layout.slot_units,
            true,
            false,
        ),
        (
            "one unit more than a slot",
            Base::Absent,
            |record, _, layout| named(record).units = layout.slot_units + 1,
            false,
            false,
        ),
    ];
    for (row, base, moved, fits, adopts) in rows {
        let behind = moved_behind_the_open(warm_volume_certified(0), (Opened, base, false), moved);
        match fits {
            true => assert!(behind.starts > 0, "{row}: {behind:?}"),
            false => refused_behind_the_open(row, &behind),
        }
        if adopts {
            assert_eq!(behind.adopted.0, Opened, "{row}: {behind:?}");
            assert_eq!(behind.read, Some(behind.stored), "{row}: the adopted read");
        }
    }
}

/// Duties with no capture policy start no roll: no Publish can raise their floor, so the tenure keeps serving at its
/// bound and consumes no attempt.
#[test]
fn rolling_duties_without_a_capture_policy_start_no_roll() {
    STARTED.with(|cell| cell.set(None));
    let exit = staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = step_duties(&stage, None).rolling(deadline(), 0);
        let attempts = shard_record(&stage.store).attempts;
        let (turns, opened) = (Cell::new(0_u32), Cell::new(false));
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if turns.get() > 2_000 {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                turns.set(turns.get() + 1);
                if duties.open() == super::Open::Opened {
                    duties.roll_due = true;
                    opened.set(true);
                }
                let exit = duties.turn(owner, now);
                assert!(
                    !duties.roll_active(),
                    "no roll starts without a capture policy"
                );
                exit
            },
        );
        assert!(opened.get(), "the open reached Opened with the roll due");
        assert_eq!(
            shard_record(&stage.store).attempts,
            attempts,
            "the tenure consumes no attempt"
        );
        served.exit
    });
    assert_eq!(STARTED.with(Cell::get), None);
    assert_eq!(exit, Exit::Stopped);
}

/// Seeds `seeds`, each `cycles` tenures that each roll on a bound the seed draws (the suffix bound, no free slot or a
/// placement refusal), followed by one restart. Every tenure after a roll first serves exactly the objects the
/// earlier tenures acknowledged and answers missing for every other key, and every roll keeps the generation, the
/// volume and the owner and leaves the next tenure at `E + 1`. Returns one line per seed and a summary line, or the
/// first mismatch with its seed and cycle.
pub(crate) fn rolling_cycles(
    seeds: std::ops::RangeInclusive<u64>,
    cycles: usize,
) -> Result<Vec<String>, String> {
    let mut lines = Vec::new();
    let mut totals = [0_u64; 4];
    let (mut fills, mut removals, mut checks) = (0, 0, 0);
    for seed in seeds.clone() {
        let _run = crate::storage::device::sim::Run::hold(seed);
        let mut choices = Choices::of(seed);
        let mut held: Held = warm_objects();
        let mut reached = Reached::default();
        let mut volume = warm_volume_certified(0);
        let mut drawn = [0_u64; 4];
        for at in 0..=cycles {
            let failed = |failure: String| format!("seed {seed} cycle {at}: {failure}");
            let before = shard_record(&volume.0);
            let trigger = (at < cycles).then(|| {
                let at = choices.next(4) as usize;
                drawn[at] += 1;
                [
                    Trigger::Handoff,
                    Trigger::Slot,
                    Trigger::Placement,
                    Trigger::Early,
                ][at]
            });
            STARTED.with(|cell| cell.set(None));
            let (next, _, _) = run_cycle(volume, &mut held, &mut choices, &mut reached, trigger)
                .map_err(failed)?;
            let started = STARTED.with(Cell::get);
            let unpublished = trigger.is_some_and(|trigger| trigger != Trigger::Handoff);
            if trigger.is_some()
                && (started.is_none()
                    || unpublished && started != Some(ExitKind::Roll { publish: false }))
            {
                return Err(failed(format!("{trigger:?} started the roll {started:?}")));
            }
            let after = shard_record(&next.0);
            let kept = |record: &ShardRecord| (record.generation, record.active, record.owner);
            if kept(&after) != kept(&before) || after.attempts != before.attempts + 1 {
                return Err(failed(format!(
                    "the record moved from {before:?} to {after:?}"
                )));
            }
            volume = next;
        }
        lines.push(format!(
            "rolling: seed {seed} cycles {cycles}: every tenure after a roll held every acknowledged mutation; \
             handoff {}; slot {}; placement {}; early {}; fills {}; removals {}; checks {}; identity {:016x}",
            drawn[0], drawn[1], drawn[2], drawn[3], reached.fills, reached.removals, reached.checks, reached.identity
        ));
        for (total, count) in totals.iter_mut().zip(drawn) {
            *total += count;
        }
        fills += reached.fills;
        removals += reached.removals;
        checks += reached.checks;
    }
    lines.push(format!(
        "rolling: {} seeds of {cycles} rolls; handoff {}; slot {}; placement {}; early {}; fills {fills}; \
         removals {removals}; checks {checks}",
        seeds.count(),
        totals[0],
        totals[1],
        totals[2],
        totals[3],
    ));
    Ok(lines)
}

#[test]
fn two_seeded_roll_cycles_restart_at_e_plus_one_with_every_acknowledged_mutation() {
    let lines = crate::host::serve::tests::inline(|| rolling_cycles(7..=8, 2))
        .unwrap_or_else(|failure| panic!("{failure}"));
    assert_eq!(lines, PINNED, "{lines:#?}");
}

const PINNED: [&str; 3] = [
    "rolling: seed 7 cycles 2: every tenure after a roll held every acknowledged mutation; handoff 0; slot 1; \
     placement 1; early 0; fills 16; removals 17; checks 36; identity 4593002f91fa6782",
    "rolling: seed 8 cycles 2: every tenure after a roll held every acknowledged mutation; handoff 2; slot 0; \
     placement 0; early 0; fills 31; removals 31; checks 36; identity df3059a9b2de990b",
    "rolling: 2 seeds of 2 rolls; handoff 2; slot 1; placement 1; early 0; fills 47; removals 48; checks 72",
];

/// Two tenures that roll on a placement refusal before any Publish leave the third tenure a delta region its required
/// history fills; that tenure's open settles with the log closed, its due Publish raises the floor, the open reserves
/// its suffix, and the tenure acknowledges mutations and serves every earlier acknowledged one.
fn two_unpublished_rolls_then_a_restart() -> Result<(u32, u64), String> {
    crate::host::serve::tests::inline(|| {
        let mut volume = warm_volume_certified(0);
        let mut held: Held = warm_objects();
        let (mut choices, mut reached) = (Choices::of(3), Reached::default());
        for _ in 0..2 {
            let start = shard_record(&volume.0).checkpoint;
            let (next, named, _) = run_cycle(
                volume,
                &mut held,
                &mut choices,
                &mut reached,
                Some(Trigger::Early),
            )?;
            if named != start {
                return Err(format!("an early roll published {named:?}"));
            }
            volume = next;
        }
        let ancestry = shard_record(&volume.0).ancestry.as_slice().len() as u32;
        let acknowledged = reached.fills + reached.removals;
        let (volume, _, _) = cycle(volume, &mut held, &mut choices, &mut reached)?;
        cycle(volume, &mut held, &mut choices, &mut reached)?;
        Ok((ancestry, reached.fills + reached.removals - acknowledged))
    })
}

#[test]
fn a_tenure_after_two_unpublished_rolls_publishes_reopens_and_admits_mutations() {
    let (ancestry, mutations) =
        two_unpublished_rolls_then_a_restart().unwrap_or_else(|failure| panic!("{failure}"));
    assert!(
        ancestry >= 2,
        "two unpublished tenures left their suffixes: {ancestry}"
    );
    assert!(
        mutations > 0,
        "the tenures after them acknowledged mutations"
    );
}

#[test]
fn control_an_open_that_stops_on_a_full_region_stalls_the_next_tenure() {
    STOPPED_OPEN.with(|cell| cell.set(true));
    let stalled = two_unpublished_rolls_then_a_restart();
    STOPPED_OPEN.with(|cell| cell.set(false));
    let failure = stalled.expect_err("FP-HAND-09: the planted open passed");
    assert!(failure.contains("stalled"), "{failure}");
}

/// After two unpublished rolls the third tenure's log stays closed, and every Publish of its capture passes is
/// refused (a planted stale epoch), which quarantines each free checkpoint slot. The tenure reaches the slot bound
/// with no suffix of its own and exits by `trigger` on its confirmed record: the bound roll for
/// [`Trigger::Closed`], an authenticated restart request for [`Trigger::RequestedClosed`]. The next tenure then
/// publishes, reopens its log and acknowledges mutations, with every earlier acknowledged object served.
fn a_closed_log_tenure_out_of_slots(trigger: Trigger) -> Result<u64, String> {
    use super::capture::STALE_EPOCH;
    crate::host::serve::tests::inline(|| {
        let mut volume = warm_volume_certified(0);
        let mut held: Held = warm_objects();
        let (mut choices, mut reached) = (Choices::of(3), Reached::default());
        for _ in 0..2 {
            let early = Some(Trigger::Early);
            (volume, _, _) = run_cycle(volume, &mut held, &mut choices, &mut reached, early)?;
        }
        let before = shard_record(&volume.0);
        let acknowledged = reached.fills + reached.removals;
        reset();
        STALE_EPOCH.with(|stale| stale.set(true));
        let rolled = run_cycle(volume, &mut held, &mut choices, &mut reached, Some(trigger));
        STALE_EPOCH.with(|stale| stale.set(false));
        let (volume, _, _) = rolled.map_err(|failure| match resumed_reason() {
            Some(reason) => format!("{failure}; the exit resumed {reason:?}"),
            None => failure,
        })?;
        if reached.fills + reached.removals != acknowledged {
            return Err("the closed-log tenure acknowledged a mutation".into());
        }
        let kind = STARTED.with(Cell::get);
        let expected = match trigger {
            Trigger::RequestedClosed => ExitKind::Restart,
            _ => ExitKind::Roll { publish: false },
        };
        if kind != Some(expected) {
            return Err(format!("the closed-log tenure started {kind:?}"));
        }
        let after = shard_record(&volume.0);
        if (after.checkpoint, after.cut, after.attempts)
            != (before.checkpoint, before.cut, before.attempts + 1)
            || (after.owner, after.standby) != (before.owner, before.standby)
        {
            return Err(format!(
                "the roll moved the record: {before:?} to {after:?}"
            ));
        }
        let (volume, named, _) = cycle(volume, &mut held, &mut choices, &mut reached)?;
        if named == before.checkpoint {
            return Err("the tenure after the roll published nothing".into());
        }
        cycle(volume, &mut held, &mut choices, &mut reached)?;
        Ok(reached.fills + reached.removals - acknowledged)
    })
}

#[test]
fn a_closed_log_tenure_out_of_slots_rolls_and_the_next_tenure_reopens() {
    let mutations = a_closed_log_tenure_out_of_slots(Trigger::Closed)
        .unwrap_or_else(|failure| panic!("{failure}"));
    assert!(mutations > 0, "the next tenure acknowledged mutations");
}

/// FP-HAND-09: a requested restart whose capture start finds no free slot stops mutations on its Publish outcome,
/// and the closed log's evidence reaches the machine before the next clock reading, so the restart confirms the
/// record and restarts where it would otherwise seal, certify the predecessors' end against the cut and resume `cut`.
#[test]
fn a_requested_restart_on_a_closed_log_out_of_slots_confirms_and_restarts() {
    let mutations = a_closed_log_tenure_out_of_slots(Trigger::RequestedClosed)
        .unwrap_or_else(|failure| panic!("{failure}"));
    assert!(mutations > 0, "the next tenure acknowledged mutations");
}

#[test]
fn control_closed_log_evidence_fed_only_at_its_slot_resumes_the_requested_restart_cut() {
    let stalled = with_plant(Plant::UnopenedAtItsSlot, || {
        a_closed_log_tenure_out_of_slots(Trigger::RequestedClosed)
    });
    let failure = stalled.expect_err("FP-HAND-09: the planted driver restarted");
    assert!(
        failure.contains("stalled") && failure.contains("resumed Cut"),
        "{failure}"
    );
}

#[test]
fn control_a_machine_requiring_an_own_suffix_stalls_the_closed_log_tenure() {
    use crate::failover::planned::machine::tests::{Plant, with_plant};
    let stalled = with_plant(Plant::OwnSuffixRequired, || {
        a_closed_log_tenure_out_of_slots(Trigger::Closed)
    });
    let failure = stalled.expect_err("FP-HAND-09: the planted machine passed");
    assert!(failure.contains("stalled"), "{failure}");
}

#[test]
fn a_shared_tenure_whose_record_names_a_standby_rolls_at_its_bound_inside_the_least_period() {
    let before = shard_record(&warm_volume_certified(0).0);
    assert!(before.standby.is_some(), "premise");
    assert_eq!(before.reach, Reach::Shared, "premise");
    LEAST_US.with(|least| least.set(u64::MAX));
    let rolled = roll_then_restart(Trigger::Handoff, 7);
    LEAST_US.with(|least| least.set(0));
    let rolled = rolled.unwrap_or_else(|failure| panic!("{failure}"));
    assert_eq!(rolled.kind, Some(ExitKind::Roll { publish: true }));
    assert_eq!(rolled.rolled.standby, before.standby);
    assert_eq!(rolled.rolled.attempts, before.attempts + 1);
}

fn restart_request_at_the_bound(next: Option<Box<dyn super::Composes>>) -> (Exit, u32, u32) {
    use super::step_tests::Churn;
    use crate::failover::planned::Kind;
    use crate::failover::takeover::tests::designate;
    use crate::storage::warm_sim::{layout, region};

    let volume = warm_volume_certified(0);
    designate(&volume.0, None);
    let before = shard_record(&volume.0);
    assert_eq!(
        (before.reach, before.standby),
        (Reach::Shared, None),
        "premise"
    );
    reset();
    crate::net::owner_drain_tests::reset_drains();
    let (exit, after, refused) = staged_over(volume, |mut stage| {
        stage.rounds.write_once(&layout());
        let store = stage.store.clone();
        let storage = stage.storage;
        let mut duties = step_duties(&stage, Some(policy_every(NEVER)))
            .requesting(super::transfer_tests::key(), deadline());
        if let Some(next) = next {
            duties = duties.composing(next);
        }
        let mut churn = Churn::new();
        let (mut asked, mut held) = (false, 0_u32);
        let stop = Cell::new(false);
        let (ended, _) = stage.serve_until(
            |_, _, halt| {
                if stop.get() {
                    halt.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                if duties.open() != super::Open::Opened {
                    return exit;
                }
                let recorded = storage.with_suffix(|log| log.recorded()).unwrap();
                let head = storage.with_suffix(|log| log.head()).unwrap();
                if churn.refusing < 4 || head != recorded.start + region() {
                    churn.step(owner, storage, now);
                    return exit;
                }
                if !asked {
                    let record = shard_record(&store);
                    let bytes = super::transfer_tests::sealed(&record, Kind::Restart, 1);
                    duties.deliver(&bytes);
                    asked = true;
                }
                held += 1;
                stop.set(held > 2_000);
                exit
            },
        );
        (ended.exit, shard_record(&store), churn.refusing)
    });
    assert!(refused >= 4, "the tenure stood at its bound");
    assert_eq!(started_kind(), Some(ExitKind::Restart));
    assert_eq!(
        (after.attempts, after.standby),
        (before.attempts + 1, None),
        "the restart's own bump alone"
    );
    let drains = crate::net::owner_drain_tests::drains_begun();
    (exit, drains, resumes())
}

#[test]
fn a_restart_request_over_a_shared_record_with_no_standby_restarts_where_the_next_start_is_composed()
 {
    let (exit, drains, resumes) = restart_request_at_the_bound(Some(hosted()));
    assert_eq!(exit, Exit::Rerun(crate::host::Rerun::Planned));
    assert_eq!((resumes, resumed_reason()), (0, None));
    assert!(drains > 0, "the restart drained");
    let (exit, drains, _) = restart_request_at_the_bound(None);
    assert_eq!(
        (exit, resumed_reason()),
        (Exit::Stopped, Some(Resume::Store)),
        "no composition of the next start"
    );
    assert_eq!(drains, 0, "a drain stage ahead of the resume");
}

struct LatePublish {
    exit: Exit,
    kinds: Vec<ExitKind>,
    record: ShardRecord,
    session: u64,
    fills_behind_the_cut: u32,
    head_above_cut: u64,
    busy_turns: u32,
    starts_under_the_mutex: u32,
}

fn exit_whose_publish_lands_behind_its_deadline(
    request: Option<crate::failover::planned::Kind>,
    refused_by_the_store: bool,
    (second_start_above, second_start_busy_turns): (u64, u32),
) -> LatePublish {
    use super::capture_tests::Unanswered;
    use super::step_tests::{Churn, STEP_US, plan_reserve_in_small, step_duties_on};

    reset();
    let kinds = std::cell::RefCell::new(Vec::new());
    let _reserve = plan_reserve_in_small();
    staged_over(warm_volume_certified(0), |mut stage| {
        let store = stage.store.clone();
        let unanswered = Unanswered::over(&store, Arm::Unavailable);
        let armed = std::rc::Rc::clone(&unanswered.armed);
        let cap = Deadline::new(STAGE_ONE_CAP_US).unwrap();
        let duties = step_duties_on(&stage, unanswered, Some(policy_every(NEVER)), STEP_US);
        let mut duties = match request {
            Some(_) => duties.requesting(super::transfer_tests::key(), cap),
            None => duties.rolling(cap, 0),
        };
        let storage = stage.storage;
        let mut churn = Churn::new();
        let (mut asked, mut held, mut session) = (0_u8, false, 0_u64);
        let (mut above, mut busy_turns, mut starts_under_the_mutex) = (0_u64, 0_u32, 0_u32);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                set_clock(storage, &[Some(nanos(now))]);
                session = owner.tenure().get();
                let record = shard_record(&store);
                let own = (record.checkpoint).is_some_and(|named| named.session == session);
                let opened = duties.open() == super::Open::Opened;
                let resumed = resumes() > 0;
                let head = storage.with_suffix(|log| log.head());
                let head = head.expect("the capture mutex is free between two turns");
                let short = own && head.saturating_sub(record.cut) < second_start_above;
                let wanted = match (resumed, (own && !short) || refused_by_the_store) {
                    (false, _) => 1,
                    (true, true) => 2,
                    (true, false) => asked,
                };
                if opened && asked < wanted && !duties.roll_active() {
                    match request {
                        Some(kind) => {
                            let bytes = super::transfer_tests::sealed(&record, kind, wanted);
                            duties.deliver(&bytes);
                        }
                        None => duties.roll_due = true,
                    }
                    asked = wanted;
                }
                let probes = asked == 2 && second_start_busy_turns > 0 && busy_turns == 0;
                if probes && !duties.roll_starting(owner, now) {
                    (duties.roll_due, asked) = (false, 1);
                }
                let pass = &duties.capture.as_ref().unwrap().pass;
                let staged = matches!(pass, Pass::Writing { .. } | Pass::Proving { .. });
                if duties.roll_active() && staged && !resumed && !held {
                    held = true;
                    match refused_by_the_store {
                        true => armed.set(true),
                        false => duties.lane.inline_mut().defer(),
                    }
                }
                if resumed {
                    while duties.lane.inline_mut().release_deferred() {}
                }
                let churns = churn.published == 0 || short;
                if resumed && request.is_none() && starts() == 1 && churns {
                    churn.step(owner, storage, now);
                }
                let busy = resumed
                    && asked == 2
                    && busy_turns < second_start_busy_turns
                    && starts_under_the_mutex == 0;
                let exit = match busy {
                    true => {
                        let before = starts();
                        busy_turns += u32::from(duties.roll_starting(owner, now));
                        let exit = storage.with_suffix(|_| duties.turn(owner, now));
                        starts_under_the_mutex += starts() - before;
                        exit.expect("the capture mutex")
                    }
                    false => duties.turn(owner, now),
                };
                if starts() as usize > kinds.borrow().len() {
                    kinds.borrow_mut().extend(started_kind());
                    let head = storage.with_suffix(|log| log.head());
                    let head = head.expect("the capture mutex is free behind a turn");
                    above = head.saturating_sub(shard_record(&store).cut);
                }
                exit
            },
        );
        LatePublish {
            exit: served.exit,
            kinds: kinds.take(),
            record: shard_record(&store),
            session,
            fills_behind_the_cut: churn.published,
            head_above_cut: above,
            busy_turns,
            starts_under_the_mutex,
        }
    })
}

#[test]
fn a_roll_whose_publish_lands_behind_its_deadline_runs_again_with_no_publish() {
    let late = exit_whose_publish_lands_behind_its_deadline(None, false, (0, 0));
    assert_eq!(late.exit, Exit::Rerun(crate::host::Rerun::Planned));
    assert_eq!(
        late.kinds,
        [
            ExitKind::Roll { publish: true },
            ExitKind::Roll { publish: false }
        ],
        "the second start takes the publication of the first start's pass"
    );
    assert_eq!((resumes(), resumed_reason()), (1, Some(Resume::Deadline)));
    let named = late
        .record
        .checkpoint
        .expect("the record names a checkpoint");
    assert_eq!(
        (named.session, named.capture),
        (late.session, 1),
        "the tenure's one pass"
    );
    let own = (late.record.ancestry.as_slice().iter())
        .find(|suffix| suffix.session == late.session)
        .expect("the record holds the tenure's suffix");
    assert!(
        late.fills_behind_the_cut > 0,
        "a fill published behind the resume"
    );
    assert!(
        own.certified > late.record.cut,
        "the certified suffix holds the blocks behind the publication's cut"
    );
}

#[test]
fn a_roll_whose_publish_the_store_refused_publishes_at_its_next_start() {
    let late = exit_whose_publish_lands_behind_its_deadline(None, true, (0, 0));
    assert_eq!(late.exit, Exit::Rerun(crate::host::Rerun::Planned));
    assert_eq!(
        late.kinds,
        [ExitKind::Roll { publish: true }; 2],
        "no publication of the tenure stands behind a Publish the store refused"
    );
    assert_eq!((resumes(), resumed_reason()), (1, Some(Resume::Store)));
    let named = late
        .record
        .checkpoint
        .expect("the record names a checkpoint");
    assert_eq!((named.session, named.capture), (late.session, 2));
}

#[test]
fn a_roll_takes_a_publication_up_to_half_the_region_below_the_head_and_none_beyond() {
    let margin = super::step_tests::wide().margin;
    const REGION: u64 = 40 - 18;
    let taken = [
        ExitKind::Roll { publish: true },
        ExitKind::Roll { publish: false },
    ];
    for above in [margin + 1, 2 * margin + 1, REGION / 2] {
        let late = exit_whose_publish_lands_behind_its_deadline(None, false, (above, 0));
        assert_eq!(late.exit, Exit::Rerun(crate::host::Rerun::Planned));
        assert_eq!(late.head_above_cut, above, "the head at the second start");
        assert_eq!(
            late.kinds, taken,
            "a publication {above} blocks below the head stands"
        );
        let named = late.record.checkpoint.expect("a checkpoint is named");
        assert_eq!((named.session, named.capture), (late.session, 1));
    }
    let _region = crate::storage::warm_sim::regioned(16);
    let beyond = 16 / 2 + 1;
    let late = exit_whose_publish_lands_behind_its_deadline(None, false, (beyond, 0));
    assert_eq!(late.exit, Exit::Rerun(crate::host::Rerun::Planned));
    assert_eq!(late.head_above_cut, beyond, "the head at the second start");
    assert_eq!(
        late.kinds,
        [ExitKind::Roll { publish: true }; 2],
        "a publication {beyond} blocks below the head is replaced by the roll's own pass"
    );
    let named = late.record.checkpoint.expect("a checkpoint is named");
    assert_eq!((named.session, named.capture), (late.session, 2));
}

#[test]
fn a_roll_over_a_standing_publication_waits_for_a_busy_capture_mutex_and_starts_with_no_publish() {
    let late = exit_whose_publish_lands_behind_its_deadline(None, false, (0, 3));
    assert_eq!(late.exit, Exit::Rerun(crate::host::Rerun::Planned));
    assert_eq!(
        late.starts_under_the_mutex, 0,
        "a turn that cannot read the log's head starts no roll"
    );
    assert_eq!(
        late.busy_turns, 3,
        "three turns on which the roll starts ran with the capture mutex held"
    );
    assert_eq!(
        late.kinds,
        [
            ExitKind::Roll { publish: true },
            ExitKind::Roll { publish: false }
        ],
        "the start behind the busy turns takes the publication that stands"
    );
    let named = late.record.checkpoint.expect("a checkpoint is named");
    assert_eq!((named.session, named.capture), (late.session, 1));
}

#[test]
fn a_repeated_restart_request_behind_a_deadline_resume_takes_the_pass_of_the_resumed_try() {
    let kind = crate::failover::planned::Kind::Restart;
    let late = exit_whose_publish_lands_behind_its_deadline(Some(kind), false, (0, 0));
    assert_eq!(late.exit, Exit::Rerun(crate::host::Rerun::Planned));
    assert_eq!(late.kinds, [ExitKind::Restart; 2]);
    assert_eq!((resumes(), resumed_reason()), (1, Some(Resume::Deadline)));
    let named = late
        .record
        .checkpoint
        .expect("the record names a checkpoint");
    assert_eq!(
        (named.session, named.capture),
        (late.session, 1),
        "the pass of the resumed try"
    );
}

#[test]
fn a_repeated_transfer_request_behind_a_deadline_resume_takes_the_pass_of_the_resumed_try() {
    let target = shard_record(&warm_volume_certified(0).0).standby;
    let target = target.expect("the fixture names a standby");
    let kind = crate::failover::planned::Kind::Transfer { target };
    let late = exit_whose_publish_lands_behind_its_deadline(Some(kind), false, (0, 0));
    assert_eq!(late.exit, Exit::Stopped);
    assert_eq!(late.kinds, [ExitKind::Transfer { target }; 2]);
    assert_eq!((resumes(), resumed_reason()), (1, Some(Resume::Deadline)));
    let named = late
        .record
        .checkpoint
        .expect("the record names a checkpoint");
    assert_eq!(
        (named.session, named.capture),
        (late.session, 1),
        "the pass of the resumed try"
    );
    assert_eq!(late.record.owner, target, "the transfer committed");
}

#[test]
fn the_line_of_a_roll_behind_a_failed_metadata_write_names_its_cause_and_its_start() {
    use crate::host::duties::StrayedRoll;

    let at_once = StrayedRoll::AtOnce.to_string();
    let aged = StrayedRoll::Aged {
        least_us: 50_000_000,
    }
    .to_string();
    for line in [&at_once, &aged] {
        assert!(line.contains("(journal-write-failed)"), "{line}");
    }
    assert!(
        at_once.ends_with("it starts with no wait for the tenure's age"),
        "{at_once}"
    );
    assert!(aged.contains("once the tenure is 50 s old"), "{aged}");
}

#[test]
fn sixty_four_owners_that_stop_fills_in_one_turn_ask_for_their_rolls_apart_and_inside_ten_minutes()
{
    use super::roll::kept_wait_us;
    const TEN_MINUTES_US: u64 = 600_000_000;
    const MINUTE_US: u64 = 60_000_000;
    assert_eq!(
        kept_wait_us(7, 3 << 32 | 2),
        36_662_638,
        "0x0fa4_89ab_86be_2f90 * 600_000_000 / 2^64"
    );
    type Sessions = fn(u32) -> u64;
    let sessions: [(&str, Sessions); 4] = [
        ("one session for all", |_| 1 << 32 | 1),
        ("the epoch rises with the shard", |shard| {
            1 << 32 | u64::from(shard)
        }),
        ("the epoch falls with the shard", |shard| {
            1 << 32 | u64::from(200 - shard % 100)
        }),
        ("the generation rises with the shard", |shard| {
            u64::from(shard) << 32 | 1
        }),
    ];
    for (name, session) in sessions {
        for first in [1, 5_000] {
            let mut waits: Vec<u64> = (first..first + 64)
                .map(|shard| kept_wait_us(shard, session(shard)))
                .collect();
            waits.sort_unstable();
            assert!(waits[63] < TEN_MINUTES_US, "{name} from {first}: {waits:?}");
            assert!(
                waits.windows(2).all(|pair| pair[0] != pair[1]),
                "{name} from {first}"
            );
            let most = waits.iter().map(|at| {
                waits
                    .iter()
                    .filter(|w| (*at..at + MINUTE_US).contains(w))
                    .count()
            });
            let most = most.max().expect("64 owners");
            assert!(
                most <= 20,
                "{name} from {first}: {most} of 64 ask inside one minute: {waits:?}"
            );
        }
    }
}

#[test]
fn the_line_of_stopped_fills_names_its_cause_the_kept_units_and_what_ends_the_tenure() {
    use crate::host::duties::StoppedFills;
    for (rolls, end) in [
        (true, "asks for its roll within 600 s"),
        (false, "until a person or another roll ends it"),
    ] {
        let line = StoppedFills {
            kept_units: 63,
            rolls,
        }
        .to_string();
        assert!(line.contains("(payload-write-failed)"), "{line}");
        assert!(line.contains(" 63 units stay out of use"), "{line}");
        assert!(line.contains("until the volume attaches again"), "{line}");
        assert!(line.ends_with(end), "{line}");
    }
}

/// Which turn of [`roll_held_to_its_deadline`] pauses between its sample and its steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Paused {
    /// The turn that starts the roll.
    AtTheStart,
    /// The first turn of the running roll that samples the clock less than the pause ahead of the deadline.
    AheadOfTheDeadline,
}

/// What [`roll_held_to_its_deadline`] read of its roll: the sample of the turn that started it, the sample of the
/// turn that resumed it with the reason, and the readings of the turn clock behind the sample that the starting
/// turn and the resuming turn each made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct HeldRoll {
    started: Option<u64>,
    resumed: Option<(u64, Resume)>,
    reads: (u32, u32),
}

/// The pause of [`roll_held_to_its_deadline`] and of the roll that pauses beside a queued result, a tenth of the
/// roll's cap.
const HELD_PAUSE_US: u64 = STAGE_ONE_CAP_US / 10;

/// A bound roll under a cap of [`STAGE_ONE_CAP_US`] whose capture's Publish the lane holds, so the roll stands in
/// its stage 1 until its deadline resumes it. The turn `paused` names pauses for [`HELD_PAUSE_US`] between its
/// sample and its steps, and the next turn samples the clock behind that pause.
fn roll_held_to_its_deadline(paused: Paused) -> HeldRoll {
    reset();
    staged_over(warm_volume_certified(0), |mut stage| {
        let cap = Deadline::new(STAGE_ONE_CAP_US).unwrap();
        let mut duties = step_duties(&stage, Some(policy_every(NEVER))).rolling(cap, 0);
        let storage = stage.storage;
        let skipped = Cell::new(0);
        let mut held = false;
        let mut roll = HeldRoll {
            started: None,
            resumed: None,
            reads: (0, 0),
        };
        let (served, _) = stage.serve_until(
            |rounds, _, _| rounds.skip.set(rounds.skip.get() + skipped.take()),
            |owner, now| {
                if roll.resumed.is_some() {
                    return Some(Exit::Stopped);
                }
                set_clock(storage, &[Some(nanos(now))]);
                duties.roll_due |= duties.open() == super::Open::Opened;
                let pass = &duties.capture.as_ref().unwrap().pass;
                let staged = matches!(pass, Pass::Writing { .. } | Pass::Proving { .. });
                if duties.roll_active() && staged && !held {
                    held = true;
                    duties.lane.inline_mut().defer();
                }
                let pauses = match (paused, roll.started) {
                    (Paused::AtTheStart, started) => started.is_none(),
                    (Paused::AheadOfTheDeadline, Some(started)) => {
                        now + HELD_PAUSE_US >= started + STAGE_ONE_CAP_US
                    }
                    (Paused::AheadOfTheDeadline, None) => false,
                };
                let pause_us = if pauses { HELD_PAUSE_US } else { 0 };
                let (exit, reads) =
                    super::tests::turn_behind_a_pause(&mut duties, owner, now, pause_us);
                if roll.started.is_none() && duties.roll_active() {
                    (roll.started, roll.reads.0) = (Some(now), reads);
                    skipped.set(pause_us);
                } else if let Some(reason) = resumed_reason() {
                    (roll.resumed, roll.reads.1) = (Some((now, reason)), reads);
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert!(held, "the lane held the roll's Publish");
        roll
    })
}

/// A planned exit's deadline is judged on the clock at the roll's step. The turn here that samples the clock
/// less than the pause ahead of the roll's deadline pauses past it before its steps: the roll resumes `deadline`
/// in that turn. Judging the deadline on the turn's sample would carry the drain into the next turn, behind the
/// deadline. Each turn of a running roll reads the turn clock behind its sample once.
#[test]
fn a_roll_whose_turn_pauses_past_its_deadline_resumes_in_that_turn() {
    let roll = roll_held_to_its_deadline(Paused::AheadOfTheDeadline);
    let due = roll.started.expect("the roll started") + STAGE_ONE_CAP_US;
    let (resumed, reason) = roll.resumed.expect("the roll resumed");
    assert_eq!(reason, Resume::Deadline);
    assert!(
        resumed < due && resumed + HELD_PAUSE_US >= due,
        "the roll resumed in the turn sampled at {resumed}, and its deadline is {due}: the resuming turn samples \
         the clock ahead of the deadline and steps at or past it"
    );
    assert_eq!(
        roll.reads,
        (1, 1),
        "the readings of the clock behind the sample in the starting turn and in the resuming turn"
    );
}

/// A bound roll's cap counts from the roll's start. The turn here that starts the roll pauses between its sample
/// and its steps, and the roll resumes `deadline` on the first turn sampled at or past the cap behind the start.
/// Counting the cap from the starting turn's sample would end the roll's deadline early by the pause.
#[test]
fn a_roll_started_behind_a_pause_counts_its_cap_from_its_start() {
    let roll = roll_held_to_its_deadline(Paused::AtTheStart);
    let due = roll.started.expect("the roll started") + HELD_PAUSE_US + STAGE_ONE_CAP_US;
    let (resumed, reason) = roll.resumed.expect("the roll resumed");
    assert_eq!(reason, Resume::Deadline);
    let round = crate::host::serve::loop_tests::ROUND_US;
    assert!(
        (due..due + round).contains(&resumed),
        "the roll resumed in the turn sampled at {resumed}, and its deadline, the cap behind its start, is {due}"
    );
    assert_eq!(
        roll.reads,
        (1, 1),
        "the readings of the clock behind the sample in the starting turn and in the resuming turn"
    );
}

#[test]
fn a_roll_with_no_capture_stops_mutations_only_behind_the_page_of_an_answered_fill() {
    use crate::net::DrainStage;
    use crate::storage::owner_fixture::try_reserve_at;
    use crate::storage::warm_sim::{formed, object_key, storage_changed};
    let _kind = crate::storage::volume_fixture::OfKind::hold(|facts| {
        facts.kind = crate::bind::DeviceKind::Nvme;
    });
    let make = || {
        formed(storage_changed(|config| {
            config.body_cap = 2 * crate::storage::IO_UNIT;
            config.volume.shared_tails = true;
            config.volume.kept_tails = 64;
        }))
    };
    let holds = crate::host::recover_tests::own_holds();
    let volume = warm_volume_certified(0);
    crate::host::serve::loop_tests::staged_over_on(volume, holds, make, |mut stage| {
        let deadline = Deadline::new(1 << 50).unwrap();
        let mut duties = step_duties(&stage, Some(policy_every(NEVER))).rolling(deadline, 0);
        let (storage, body) = (stage.storage, vec![0x5A_u8; crate::storage::IO_UNIT]);
        let (mut filling, mut answered, mut raised) = (None, false, false);
        let (mut held, mut left) = (0_u32, None);
        let frozen = Cell::new(false);
        let (served, _) = stage.serve_until(
            |rounds, _, _| rounds.frozen.set(frozen.get()),
            |owner, now| {
                set_clock(storage, &[Some(nanos(now))]);
                if !answered && duties.open() == super::Open::Opened {
                    if filling.is_none() {
                        let fill = try_reserve_at(storage, &object_key(9), 0, body.len());
                        filling = fill.map(|fill| (fill, 0));
                    }
                    let done = super::step_tests::fill(owner, storage, &mut filling, (9, &body));
                    answered = done.is_some_and(|published| published.is_ok());
                    if answered {
                        assert!(owner.fills_unrecorded(), "premise: the page is open");
                        frozen.set(true);
                    }
                }
                if answered && !raised {
                    raised = Trigger::Early.plant(&mut duties);
                }
                let exit = duties.turn(owner, now);
                if owner.draining() == Some(DrainStage::Fills) && owner.fills_unrecorded() {
                    held += 1;
                    frozen.set(held < 20);
                }
                if owner.draining() == Some(DrainStage::Mutations) || exit.is_some() {
                    left.get_or_insert(owner.fills_unrecorded());
                }
                exit
            },
        );
        assert_eq!((held >= 20, left), (true, Some(false)), "held {held}");
        assert_eq!(served.exit, Exit::Rerun(crate::host::Rerun::Planned));
    });
}

#[path = "duties_roll_certified_end_tests.rs"]
mod certified_end_tests;
