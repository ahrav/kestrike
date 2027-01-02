//! The planned-exit driver of authenticated requests: the owner's request intake, its one ledger beside the roll,
//! the transfer to the named standby through the store lane, the target's activation through its restart's lineage
//! arm, and the requested same-host restart.

use std::cell::Cell;
use std::num::NonZeroU32;
use std::rc::Rc;

use crate::host::Exit;
use crate::host::serve::loop_tests::TestOwner;

use crate::failover::planned::{Binding, Kind, PlannedRequest, RequestKey, Sequence, encode};
use crate::failover::records::ShardRecord;
use crate::failover::report::ExitOperation;

#[path = "duties_transfer_target_tests.rs"]
mod target_tests;

#[path = "duties_finding_controls_tests.rs"]
mod finding_tests;

#[path = "duties_restart_admission_tests.rs"]
mod admission_tests;

#[path = "duties_transfer_writes_tests.rs"]
mod writes_tests;

#[path = "duties_transfer_membership_tests.rs"]
mod membership_tests;

#[path = "handoff_replay_tests.rs"]
mod handoff_replay_tests;

/// A driver defect a control plants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Plant {
    /// The transfer is submitted with the authority still serving and the owner open.
    EmitAfterTransfer,
    /// The withdrawal reopens admission and the transfer follows 40 turns later over the certified read, so FILLs and
    /// INVALIDATEs land after the seal and outside the certified cut.
    MutationsAfterSeal,
}

thread_local! {
    /// The machine state at whose first turn the harness's tenure crashes.
    static CRASH_AT: Cell<Option<crate::failover::planned::State>> = const { Cell::new(None) };
    static BOUND: std::cell::RefCell<Vec<Binding>> = const { std::cell::RefCell::new(Vec::new()) };
    static PLANTED: Cell<Option<Plant>> = const { Cell::new(None) };
    /// The seed, the cycle and the object of a control's flip: before that tenure [`handoff_cycles`] puts the object
    /// of its expected set back to the warm volume's.
    static FLIP_AT: Cell<Option<(u64, usize, u8)>> = const { Cell::new(None) };
    /// The seed and the cycle of a control's planted record: at that tenure's withdrawal boundary
    /// [`handoff_cycles`] rewrites the shard record so that its last suffix certifies one LSN more.
    static CERTIFY_PAST: Cell<Option<(u64, usize)>> = const { Cell::new(None) };
    static ENROLLMENT_UNREAD: Cell<bool> = const { Cell::new(false) };
    static BOUNDARY: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
    /// A test's one-shot step at the withdrawal boundary, run after the emission sample.
    static AT_BOUNDARY: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
    /// The owner turns the inline lane holds the transfer's completion for; 0 lands it at once.
    static HOLD_TRANSFER: Cell<u32> = const { Cell::new(0) };
    /// The round at which the harness stops a tenure that has not ended.
    static STOP_AT: Cell<Option<u64>> = const { Cell::new(None) };
    /// Whether the harness saw a capture pass of its tenure under way; [`over_a_pass`] delivers the request from
    /// then on.
    static PASS_WALKS: Cell<bool> = const { Cell::new(false) };
    /// Whether the tenure of [`beside_a_queued_result`] publishes a checkpoint of its own session ahead of the
    /// client's upload.
    static OWN_PUBLICATION: Cell<bool> = const { Cell::new(false) };
    /// When set, the harness holds the capture mutex across the first turn that starts in `Sealed` and records the
    /// seal there and after it.
    static BUSY_SEAL: std::cell::RefCell<Option<super::roll_tests::BusySeal>> =
        const { std::cell::RefCell::new(None) };
    /// The cause that withdraws the authority at the transfer's withdrawal, before the planned withdrawal.
    static WITHDRAWN_FIRST: Cell<Option<crate::failover::serving::Cause>> = const { Cell::new(None) };
    /// Whether the lane refuses the transfer's next submit, as a lane with `DEPTH` jobs outstanding does.
    static REFUSE_TRANSFER: Cell<bool> = const { Cell::new(false) };
    /// The machine state from whose first turn on the harness feeds the duties one frozen clock reading.
    static FREEZE_AT: Cell<Option<crate::failover::planned::State>> = const { Cell::new(None) };
    /// 1 holds the duties clock at the reading of the request receipt until a machine starts; 2 holds it there to
    /// the end of the run.
    static HOLD_CLOCK: Cell<u8> = const { Cell::new(0) };
    /// Each exit the report entry of the owner showed, in order; a changed operation or status adds one.
    static MARKS: std::cell::RefCell<Vec<crate::failover::report::Exit>> =
        const { std::cell::RefCell::new(Vec::new()) };
    /// The volume-read gate of [`Answering`]: 1 fails every volume-record read from the seal to the certify's
    /// write, which then commits a same-content shard rewrite at the next version; 2 once that happened.
    static VOLUME_GATE: Cell<u8> = const { Cell::new(0) };
    /// Whether the harness arms [`VOLUME_GATE`] at the seal.
    static GATED: Cell<bool> = const { Cell::new(false) };
    /// The store outage of a harness tenure: the machine state from whose first turn the store is down until the
    /// tenure resumes, and how the store fails while it is down.
    static OUTAGE: Cell<Option<(crate::failover::planned::State, Outage)>> = const { Cell::new(None) };
    /// Whether [`Answering`] answers no request: a read returns no value and a write is unknown and commits nothing.
    static DOWN: Cell<bool> = const { Cell::new(false) };
    /// Whether [`Answering`] returns no value for a read of a volume record.
    static VOLUME_DOWN: Cell<bool> = const { Cell::new(false) };
    /// Whether [`Answering`] returns no value for a read of a shard record.
    static SHARD_DOWN: Cell<bool> = const { Cell::new(false) };
    /// Whether the harness publishes one fresh FILL in the tenure after a resume, before it stops the tenure.
    static FILL_AFTER_RESUME: Cell<bool> = const { Cell::new(false) };
    static SERVES_ON: Cell<bool> = const { Cell::new(false) };
    /// After a resume, the harness sends the owner one GET at a time in `GETS_ON` order before stopping the tenure.
    static GETS_ON: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static READS_LESS: Cell<u32> = const { Cell::new(0) };
    /// On its first served round, each harness tenure queues the reading held here once on its volume clock.
    static CLOCK_READS: Cell<Option<crate::storage::portable::Reading>> = const { Cell::new(None) };
    /// When `LARGE_FILL` holds `(due, body)`, each harness tenure starts a FILL of [`LARGE`] with `body` body bytes
    /// on the first turn where `due(duties)` returns true.
    static LARGE_FILL: Cell<Option<(Due, usize)>> = const { Cell::new(None) };
    static LARGE_FILLED: Cell<Option<bool>> = const { Cell::new(None) };
    /// The error that ended the FILL of [`LARGE`], where one did.
    static LARGE_REFUSED: Cell<Option<crate::storage::FillPublishError>> = const { Cell::new(None) };
    /// In each harness tenure, the first `GATE_SEALED` turns satisfying `duties.roll_sealed()` consume the gate
    /// budget. The harness holds the pool gate only on those turns where `busy_turn` is false.
    static GATE_SEALED: Cell<u32> = const { Cell::new(0) };
    static GATED_TURNS: Cell<u32> = const { Cell::new(0) };
    /// The reclaim's end write of the target's attach, issued and not yet committed ([`Parking`]).
    static PARKED_END: std::cell::RefCell<Option<(crate::storage::store::Key, crate::storage::store::Write)>> =
        const { std::cell::RefCell::new(None) };
    /// The store's outcome of the parked end write once [`Answer::EndedFirst`] committed it.
    static END_OUTCOME: Cell<Option<crate::storage::store::Outcome>> = const { Cell::new(None) };
    static PROBE: std::cell::RefCell<Option<Box<Probe>>> = const { std::cell::RefCell::new(None) };
    /// Asked ahead of each plain turn of the harness with the duties, the sample of the turn that delivered the
    /// request and the turn's own sample: the value of the step that the turn clock answers each reading of that
    /// turn with, as a clock does that gave no reading, or `None` for a turn whose clock reads.
    static STEPS: std::cell::RefCell<Option<Box<Steps>>> = const { std::cell::RefCell::new(None) };
    /// The pause of the harness's next plain turn between its sample and its steps: that turn's readings of the
    /// turn clock stand this far behind its sample, and the turn behind it samples the clock behind the pause.
    static PAUSE_US: Cell<u64> = const { Cell::new(0) };
    /// The pause the harness's last turn took, which the next round's clock skips.
    static PAUSED_US: Cell<u64> = const { Cell::new(0) };
    /// The pause [`a_restart_sent_again`] gives each turn of its first restart behind the acceptance.
    static RESUME_PAUSE_US: Cell<u64> = const { Cell::new(0) };
}

type Probe = dyn for<'t, 'w> FnMut(Turn<'t, 'w>);

type Steps = dyn for<'w> FnMut(&TestDuties<'w>, Option<u64>, u64) -> Option<u64>;

/// Runs `body` with `steps` asked ahead of each plain turn of the harness.
fn stepping<T>(
    steps: impl for<'w> FnMut(&TestDuties<'w>, Option<u64>, u64) -> Option<u64> + 'static,
    body: impl FnOnce() -> T,
) -> T {
    STEPS.with(|cell| *cell.borrow_mut() = Some(Box::new(steps)));
    let out = body();
    STEPS.with(|cell| cell.borrow_mut().take());
    out
}

struct Turn<'t, 'w> {
    owner: &'t mut crate::host::serve::loop_tests::TestOwner<'w>,
    duties: &'t mut TestDuties<'w>,
    device: &'t crate::storage::device::sim::SimControl,
    store: &'t crate::storage::store::sim::Shared,
    registry: &'t crate::storage::gate_fixture::Control,
    /// `gets.0` counts the client's GETs that completed with the object's bytes and `gets.1` every other GET that
    /// ended.
    gets: (u64, u64),
    filled: Option<bool>,
    now: u64,
}

fn probed<T>(probe: impl for<'t, 'w> FnMut(Turn<'t, 'w>) + 'static, body: impl FnOnce() -> T) -> T {
    PROBE.with(|cell| *cell.borrow_mut() = Some(Box::new(probe)));
    let out = body();
    PROBE.with(|cell| cell.borrow_mut().take());
    out
}

/// How a store outage answers the requests of a draining tenure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outage {
    /// Every request fails at once: a read returns no value and a write's outcome is unknown with no commit.
    Fails,
    /// Every request fails as under [`Outage::Fails`], and its completion reaches the owner only after the outage.
    Silent,
    /// Every read of a volume record returns no value, at once; every other request is answered.
    VolumeUnread,
}

/// Runs `body` with the thread-local `cell` set to `value`, and clears it after.
fn with_cell<C: Copy + Default + 'static, T>(
    cell: &'static std::thread::LocalKey<Cell<C>>,
    value: C,
    body: impl FnOnce() -> T,
) -> T {
    cell.with(|cell| cell.set(value));
    let out = body();
    cell.with(|cell| cell.set(C::default()));
    out
}

/// Whether the harness holds the transfer's completion on the inline lane.
pub(super) fn holds_transfer() -> bool {
    HOLD_TRANSFER.with(Cell::get) > 0
}

/// The cause that withdraws the authority at the transfer's withdrawal, before the planned withdrawal.
pub(super) fn withdrawn_first() -> Option<crate::failover::serving::Cause> {
    WITHDRAWN_FIRST.with(Cell::get)
}

/// Whether [`Lane::submit`](crate::host::lane::Lane::submit) refuses this one submit of the transfer's job.
pub(crate) fn refuses_transfer() -> bool {
    REFUSE_TRANSFER.take()
}

/// Runs `body` with the transfer's completion held for `turns` owner turns.
fn holding<T>(turns: u32, body: impl FnOnce() -> T) -> T {
    HOLD_TRANSFER.with(|cell| cell.set(turns));
    let out = body();
    HOLD_TRANSFER.with(|cell| cell.set(0));
    out
}

/// Runs the harness's sample of its emission counters once, at the point where the driver withdraws the tenure for
/// its planned exit, before that withdrawal or anything after it in the same turn.
pub(super) fn boundary() {
    if let Some(sample) = BOUNDARY.with(|cell| cell.borrow_mut().take()) {
        sample();
    }
    if let Some(step) = AT_BOUNDARY.with(|cell| cell.borrow_mut().take()) {
        step();
    }
}

/// Whether the planted transfer job skips its read of the target's enrollment.
pub(crate) fn planted_enrollment_unread() -> bool {
    ENROLLMENT_UNREAD.with(Cell::get)
}

pub(super) fn planted(plant: Plant) -> bool {
    PLANTED.with(Cell::get) == Some(plant)
}

/// Whether a transfer control of the serving duties is set on the calling thread: the plant, the held transfer,
/// the withdrawal ahead of the planned one, the refused submit, the unread enrollment, a hook of the withdrawal's
/// boundary, or a plant of the roll driver.
pub(crate) fn armed() -> bool {
    PLANTED.with(Cell::get).is_some()
        || HOLD_TRANSFER.with(Cell::get) > 0
        || WITHDRAWN_FIRST.with(Cell::get).is_some()
        || REFUSE_TRANSFER.with(Cell::get)
        || ENROLLMENT_UNREAD.with(Cell::get)
        || BOUNDARY.with(|hook| hook.borrow().is_some())
        || AT_BOUNDARY.with(|hook| hook.borrow().is_some())
        || super::roll_tests::armed()
}

pub(crate) fn with_plant<T>(plant: Plant, body: impl FnOnce() -> T) -> T {
    PLANTED.with(|cell| cell.set(Some(plant)));
    let out = body();
    PLANTED.with(|cell| cell.set(None));
    out
}

/// The binding of the last request the intake decoded; the read clears every recorded binding.
fn last_bound() -> Option<Binding> {
    bindings().last().copied()
}

/// The bindings the ledger gave each request the intake decoded, in order; the read clears them.
pub(crate) fn bindings() -> Vec<Binding> {
    BOUND.with(|cell| std::mem::take(&mut *cell.borrow_mut()))
}

/// Records the binding the ledger gave the last request the intake decoded.
pub(super) fn bound(binding: Binding) {
    BOUND.with(|cell| cell.borrow_mut().push(binding));
}

/// The request key of the test hosts.
pub(crate) fn key() -> RequestKey {
    RequestKey::derive(&[0x42; 32])
}

/// A request of `kind` for the tenure `record` names, sealed for its owner, with operation and sequence `n`.
pub(crate) fn sealed(record: &ShardRecord, kind: Kind, n: u8) -> Vec<u8> {
    sealed_by(record, kind, n, NonZeroU32::new(u32::MAX).unwrap())
}

pub(crate) fn deliver<S, L, P>(duties: &mut super::Duties<'_, S, L, P>, bytes: &[u8])
where
    S: crate::storage::store::Store,
    L: crate::storage::store::WatermarkLog,
    P: crate::storage::Platform,
{
    duties.deliver(bytes);
}

/// [`sealed`] with the request's own deadline `deadline_us`.
pub(crate) fn sealed_by(
    record: &ShardRecord,
    kind: Kind,
    n: u8,
    deadline_us: NonZeroU32,
) -> Vec<u8> {
    copied(record, kind, (n, u32::from(n)), deadline_us)
}

fn copied(
    record: &ShardRecord,
    kind: Kind,
    (n, sequence): (u8, u32),
    deadline_us: NonZeroU32,
) -> Vec<u8> {
    let request = PlannedRequest {
        kind,
        operation: ExitOperation::new([n; 16]).unwrap(),
        sequence: Sequence::of(1, sequence),
        shard: record.shard,
        generation: record.generation,
        attempts: record.attempts,
        owner: record.owner,
        deadline_us,
    };
    encode(&request, &key()).to_vec()
}

/// The record the store holds for the test shard.
fn record_of(store: &crate::storage::store::sim::Shared) -> ShardRecord {
    crate::failover::restart::tests::shard_now(store)
}

/// A reservation table the owner's pair holds alone: the named standby holds no registration until its own
/// activation registers it.
fn own_alone() -> crate::storage::gate_fixture::Control {
    crate::host::fencer_tests::shared_table(vec![crate::failover::fresh::tests::registrant(
        crate::failover::restart::tests::own(),
        1,
        true,
    )])
}

/// One seed's handoff: the owner's tenure serves the warm objects, mutates, accepts a transfer to its named standby
/// and transfers; the standby's tenure then serves exactly the objects the owner held. Returns the records before the
/// owner's tenure, after its transfer and after the standby's tenure.
fn handed_over(seed: u64) -> Result<[ShardRecord; 3], String> {
    use super::roll_tests::Trigger;
    use super::step_tests::{Choices, Reached, run_cycle_as, warm_objects};
    use crate::host::recover_tests::Identity;
    let volume = crate::host::serve::tests::warm_volume_certified(0);
    let before = record_of(&volume.0);
    let registry = own_alone();
    let mut held = warm_objects();
    let _run = crate::storage::device::sim::Run::hold(seed);
    let (mut choices, mut reached) = (Choices::of(seed), Reached::default());
    crate::host::serve::tests::inline(|| {
        let (volume, _, _) = run_cycle_as(
            (Identity::owner(), registry.clone()),
            volume,
            (&mut held, &mut choices, &mut reached),
            Some(Trigger::Transfer),
        )?;
        let handed = record_of(&volume.0);
        let (volume, _, _) = run_cycle_as(
            (Identity::standby(), registry.clone()),
            volume,
            (&mut held, &mut choices, &mut reached),
            None,
        )?;
        Ok([before, handed, record_of(&volume.0)])
    })
}

/// TransferNamesStandby with HandoffCutIsExact: the owner A drains, publishes, certifies, withdraws and transfers to
/// its named standby C. The committed record names C owner at A's `E + 1` with no standby, on the same generation,
/// volume and checkpoint lineage, and C's restart activates at `E + 2` through its lineage arm and serves exactly the
/// objects A acknowledged, with every FILL and INVALIDATE A acknowledged before its drain.
#[test]
fn a_requested_transfer_hands_the_shard_to_its_standby_which_serves_every_acknowledged_mutation() {
    let [before, handed, after] = handed_over(7).unwrap_or_else(|failure| panic!("{failure}"));
    let c = crate::failover::takeover::tests::c_host();
    assert_eq!(before.standby, Some(c));
    let kept = |record: &ShardRecord| (record.generation, record.active);
    assert_eq!(kept(&handed), kept(&before));
    assert_eq!(
        (handed.owner, handed.standby, handed.attempts),
        (c, None, before.attempts + 2),
        "A's restart bumped once and its transfer consumed the next E"
    );
    assert_eq!(
        (after.owner, after.attempts),
        (c, handed.attempts + 1),
        "C activated through its own bump"
    );
}

#[test]
fn a_tenure_with_a_failed_metadata_write_rolls_at_a_transfer_request_and_the_next_hands_the_shard_over()
 {
    use super::roll_tests::{Trigger, reset, started_kind};
    use super::step_tests::{Choices, Reached, run_cycle_as, warm_objects};
    use crate::failover::planned::ExitKind;
    use crate::host::recover_tests::Identity;
    let c = crate::failover::takeover::tests::c_host();
    let mut volume = warm();
    let before = record_of(&volume.0);
    let own = before.owner;
    let registry = own_alone();
    let mut held = warm_objects();
    let (mut choices, mut reached) = (Choices::of(7), Reached::default());
    let tenures = [
        (
            (Identity::owner(), Some(Trigger::StrayedTransfer)),
            Some(ExitKind::Roll { publish: true }),
            (own, Some(c), before.attempts + 1),
        ),
        (
            (Identity::owner(), Some(Trigger::Transfer)),
            Some(ExitKind::Transfer { target: c }),
            (c, None, before.attempts + 3),
        ),
        (
            (Identity::standby(), None),
            None,
            (c, None, before.attempts + 4),
        ),
    ];
    for ((identity, trigger), started, left) in tenures {
        reset();
        let world = (identity, registry.clone());
        let kept = (&mut held, &mut choices, &mut reached);
        let cycled =
            crate::host::serve::tests::inline(|| run_cycle_as(world, volume, kept, trigger));
        let (next, _, _) = cycled.unwrap_or_else(|failure| panic!("{trigger:?}: {failure}"));
        let record = record_of(&next.0);
        assert_eq!(started_kind(), started, "{trigger:?}");
        assert_eq!(
            (record.owner, record.standby, record.attempts),
            left,
            "{trigger:?}"
        );
        volume = next;
    }
}

/// How the store answers the transfer write, the first write that names the standby owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Answer {
    /// The store commits and acknowledges it.
    Commit,
    /// The reply is lost; the write commits when `commit`.
    Unknown {
        commit: bool,
    },
    /// Another writer moved the record's version first, so the write fails its condition.
    Moved,
    /// The standby's own takeover compare-and-swap committed first, naming it owner at `E + 1`, so the transfer
    /// fails its condition.
    TakenOver,
    TakenOverUnknown,
    /// The class documents that the principal may not make the write, which does not commit.
    Denied,
    /// The write commits and its reply names a version past the next one, which the client reads as a regression
    /// after the commit.
    Skewed,
    /// The reclaim's parked end of the target's attach ([`PARKED_END`]) commits first, after the transfer job's
    /// volume read and before this write, which then commits.
    EndedFirst,
    ConfirmedFirst,
    /// The reply is lost and the store parks the write: it applies, under its version condition, only when the test
    /// releases it.
    Parked,
}

/// A store over `inner` that answers the transfer write as `answer` says and passes every other request through.
struct Answering {
    inner: crate::storage::store::sim::Shared,
    answer: Rc<Cell<Option<Answer>>>,
}

impl crate::storage::store::Store for Answering {
    fn read(
        &mut self,
        key: &crate::storage::store::Key,
    ) -> Result<Option<crate::storage::store::Item>, crate::storage::store::Unavailable> {
        let gated = VOLUME_GATE.with(Cell::get) == 1 || VOLUME_DOWN.with(Cell::get);
        if gated && matches!(key, crate::storage::store::Key::Volume(_)) {
            return Err(crate::storage::store::Unavailable);
        }
        if DOWN.with(Cell::get)
            || (SHARD_DOWN.with(Cell::get) && matches!(key, crate::storage::store::Key::Shard(_)))
        {
            return Err(crate::storage::store::Unavailable);
        }
        self.inner.read(key)
    }

    fn write(
        &mut self,
        key: &crate::storage::store::Key,
        write: &crate::storage::store::Write,
    ) -> crate::storage::store::Outcome {
        use crate::failover::records::Record;
        if DOWN.with(Cell::get) {
            return crate::storage::store::Outcome::Unknown;
        }
        let names_standby = match write {
            crate::storage::store::Write::Exact { value, .. } => ShardRecord::decode(value)
                .is_ok_and(|record| record.owner == crate::failover::takeover::tests::c_host()),
            crate::storage::store::Write::Create(_) => false,
        };
        // The certify keeps the record's checkpoint; a Publish names a new one.
        let certify = VOLUME_GATE.with(Cell::get) == 1
            && matches!(key, crate::storage::store::Key::Shard(_))
            && !names_standby
            && match write {
                crate::storage::store::Write::Exact { value, .. } => {
                    let held = self.inner.0.borrow().current(key).cloned();
                    let checkpoint =
                        |bytes: &[u8]| ShardRecord::decode(bytes).ok().map(|r| r.checkpoint);
                    held.is_some_and(|held| checkpoint(&held.value) == checkpoint(value))
                }
                crate::storage::store::Write::Create(_) => false,
            };
        if certify {
            let outcome = self.inner.write(key, write);
            crate::failover::takeover::tests::rewrite(&self.inner, |record| record);
            VOLUME_GATE.with(|cell| cell.set(2));
            return outcome;
        }
        if names_standby && let Some(answer) = self.answer.take() {
            match answer {
                Answer::Denied => {
                    return crate::storage::store::Outcome::NotCommitted(
                        crate::storage::store::Refusal::Denied,
                    );
                }
                Answer::Skewed => {
                    return match self.inner.write(key, write) {
                        crate::storage::store::Outcome::Committed(version) => {
                            let skipped = version
                                .next()
                                .and_then(crate::storage::store::Version::next);
                            crate::storage::store::Outcome::Committed(skipped.unwrap())
                        }
                        outcome => outcome,
                    };
                }
                Answer::Commit => {}
                Answer::EndedFirst | Answer::ConfirmedFirst => {
                    let (key, end) = PARKED_END
                        .with(|cell| cell.borrow_mut().take())
                        .expect("the reclaim parked its end write");
                    let committed = self.inner.write(&key, &end);
                    END_OUTCOME.with(|cell| cell.set(Some(committed)));
                    if answer == Answer::ConfirmedFirst {
                        end_again(&self.inner);
                    }
                }
                Answer::Unknown { commit } => self
                    .inner
                    .schedule(crate::storage::store::sim::Arm::Timeout { commit }),
                Answer::Parked => self.inner.schedule(crate::storage::store::sim::Arm::Hold),
                Answer::Moved => crate::failover::takeover::tests::designate(
                    &self.inner,
                    Some(crate::failover::takeover::tests::c_host()),
                ),
                Answer::TakenOver => {
                    crate::failover::takeover::tests::rewrite(&self.inner, |record| {
                        crate::failover::takeover::tests::taken(&record, record.standby.unwrap())
                    })
                }
                Answer::TakenOverUnknown => {
                    crate::failover::takeover::tests::rewrite(&self.inner, |record| {
                        crate::failover::takeover::tests::taken(&record, record.standby.unwrap())
                    });
                    let lost = crate::storage::store::sim::Arm::Timeout { commit: false };
                    self.inner.schedule(lost);
                }
            }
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

/// What one requested tenure did and left.
struct Requested {
    exit: Exit,
    /// The proof of the owner's shutdown: `AllReturned` once every command its volume accepted returned, and `None`
    /// when the teardown kept the owner.
    returned: Option<crate::storage::Quiesced>,
    /// The record the store holds after the tenure.
    record: ShardRecord,
    volume: (
        crate::storage::store::sim::Shared,
        crate::storage::device::sim::Media,
    ),
    registry: crate::storage::gate_fixture::Control,
    /// The reservation commands the tenure issued from its planned withdrawal to the end of its teardown; `None`
    /// when the driver reached no withdrawal.
    commands_after: Option<usize>,
    /// The medium commands the tenure's device took, admitted or refused, from its planned withdrawal to the end of
    /// its teardown; `None` when the driver reached no withdrawal.
    medium_after: Option<usize>,
    /// The frames the owner sent from the turn of that withdrawal on; `None` when the driver reached none.
    sends_after: Option<u64>,
    /// Whether the owner stood closed at the end of the turn of that withdrawal; `None` when the driver reached none.
    closed_after: Option<bool>,
    /// The most client datagrams sent toward the owner from the turn of that withdrawal on, delivered or still in
    /// flight, on any one round.
    delivered_after: Option<usize>,
    /// The owner turns that ran while the inline lane held the transfer's completion, and whether each of them
    /// returned no exit with the owner's handoff outstanding.
    held: (u32, bool),
    /// The Views the duties submitted on turns while the inline lane held the transfer's completion.
    views_while_held: u64,
    /// Whether the owner entered a drain stage on any turn.
    drained: bool,
    /// Whether the owner's admission stood open, with no drain stage, on the tenure's last turn.
    admission_open: bool,
    /// The `(roll_due, roll_active)` of the owner's report entry on a turn while the transfer was outstanding.
    transfer_entry: Option<(Option<bool>, Option<bool>)>,
    /// The tracked exit's status on the tenure's last turn.
    status: Option<crate::failover::report::ExitStatus>,
    /// The owner's report entry on the tenure's last turn.
    entry: Option<crate::failover::report::VolumeEntry>,
    /// The kind of exit the machine ran, if one started.
    started: Option<crate::failover::planned::ExitKind>,
    resumed: Option<crate::failover::report::Resume>,
    /// The `(roll_due, roll_active)` of the owner's report entry on a turn while a roll ran.
    rolling_entry: Option<(Option<bool>, Option<bool>)>,
    /// The client's GETs that ended while the store was down: those that completed with the object's bytes, and
    /// those that ended any other way or that the client gave up on.
    gets_down: (u64, u64),
    /// The turn clock at the request's delivery and at the tenure's resume.
    received_at: Option<u64>,
    resumed_at: Option<u64>,
    /// Whether the client's session at the request's delivery was its active session on the tenure's last turn.
    session_kept: bool,
    /// The outcome of the FILL the harness published after the resume: `Some(true)` once it published.
    filled: Option<bool>,
    /// The resumed owner's answer to each GET of [`GETS_ON`], in order: the key, the outcome and the bytes surfaced.
    served_on: Vec<(u8, crate::net::Outcome, Vec<u8>)>,
    /// The record the store held at the end of the turn that resumed the tenure.
    resumed_on: Option<ShardRecord>,
}

/// The request a tenure receives once its open settles, sealed for the tenure the record then names.
pub(crate) type Request = fn(&ShardRecord) -> Vec<u8>;

/// Whether the request goes out on a turn, from whether a roll runs then.
type Deliver = fn(bool) -> bool;

type Volume = (
    crate::storage::store::sim::Shared,
    crate::storage::device::sim::Media,
);

fn warm() -> Volume {
    crate::host::serve::tests::warm_volume_certified(0)
}

fn at_open(_: bool) -> bool {
    true
}

pub(crate) fn transfer_request(record: &ShardRecord) -> Vec<u8> {
    let target = record
        .standby
        .unwrap_or(crate::failover::takeover::tests::c_host());
    sealed(record, Kind::Transfer { target }, 1)
}

fn restart_request(record: &ShardRecord) -> Vec<u8> {
    sealed(record, Kind::Restart, 1)
}

fn other_standby() -> crate::failover::records::Host {
    crate::failover::takeover::tests::d_host()
}

fn late_transfer(record: &ShardRecord) -> Vec<u8> {
    let target = crate::failover::takeover::tests::c_host();
    assert_ne!(record.standby, Some(target));
    sealed(record, Kind::Transfer { target }, 1)
}

/// A tenure of the warm volume, with the standby holding no registration, whose duties take requests: once its open
/// settles it receives `request` and, from then on, keeps up to two GETs live, and the transfer write meets `answer`. With
/// `setup`, the duties are changed before the first turn.
fn requested(
    (volume, request, deliver): (Volume, Request, Deliver),
    answer: Answer,
    deadline: crate::failover::planned::Deadline,
    setup: impl FnOnce(&mut TestDuties<'_>),
) -> Requested {
    requested_with(
        (volume, request, deliver),
        answer,
        Built::BOTH,
        deadline,
        |duties| setup(duties.as_mut().unwrap()),
        |_| {},
    )
}

/// What [`committed_transfer`] left.
pub(crate) struct TransferLeft {
    /// The shard record ahead of the owner's tenure.
    pub(crate) before: ShardRecord,
    /// The shard record the tenure left.
    pub(crate) left: ShardRecord,
    pub(crate) store: crate::storage::store::sim::Shared,
    pub(crate) media: crate::storage::device::sim::Media,
    /// The reservation table, in which the former owner's pair holds and the standby's is not registered.
    pub(crate) registry: crate::storage::gate_fixture::Control,
    pub(crate) exit: Exit,
    /// The last status of the request the tenure tracked.
    pub(crate) status: Option<crate::failover::report::ExitStatus>,
}

/// `volume`, the warm volume, behind a transfer to its named standby that the owner's duties committed, for a case
/// that runs the hosts' next incarnations over it. The transfer runs with the recovery helpers inline, so no encode of
/// the serving tenure waits on a host thread.
pub(crate) fn committed_transfer(volume: Volume) -> TransferLeft {
    let before = record_of(&volume.0);
    let requested = crate::host::serve::tests::inline(|| {
        requested(
            (volume, transfer_request, at_open),
            Answer::Commit,
            super::roll_tests::deadline(),
            |_| {},
        )
    });
    let (store, media) = requested.volume;
    TransferLeft {
        before,
        left: requested.record,
        store,
        media,
        registry: requested.registry,
        exit: requested.exit,
        status: requested.status,
    }
}

/// The duties the harness drives.
type TestDuties<'l> = super::Duties<
    'l,
    Answering,
    crate::storage::store::sim::MemLog,
    crate::storage::test_platform::TestPlatform,
>;

/// Which builders the harness's duties went through, beside [`super::Duties::requesting`].
#[derive(Debug, Clone, Copy)]
struct Built {
    capturing: bool,
    rolling: bool,
}

impl Built {
    const BOTH: Self = Self {
        capturing: true,
        rolling: true,
    };
}

/// [`requested`] over duties `built` lists, with `each` run over the duties before every owner turn.
fn requested_with(
    (volume, request, deliver): (Volume, Request, Deliver),
    answer: Answer,
    built: Built,
    deadline: crate::failover::planned::Deadline,
    setup: impl FnOnce(&mut Option<TestDuties<'_>>),
    mut each: impl FnMut(&mut Option<TestDuties<'_>>),
) -> Requested {
    use super::step_tests::{NEVER, STEP_US, step_duties_on};
    let registry = own_alone();
    crate::host::serve::loop_tests::staged_over_on(
        volume,
        registry.clone(),
        || {
            crate::storage::warm_sim::storage_changed(|config| {
                config.volume.read_commands -= READS_LESS.get();
            })
        },
        |mut stage| {
            let answering = Answering {
                inner: stage.store.clone(),
                answer: Rc::new(Cell::new(Some(answer))),
            };
            let policy = built
                .capturing
                .then(|| super::capture_tests::policy_every(NEVER));
            let duties = step_duties_on(&stage, answering, policy, STEP_US);
            let duties = match built.rolling {
                true => duties.rolling(super::roll_tests::deadline(), 0),
                false => duties,
            };
            let mut slot = Some(duties.requesting(key(), deadline));
            setup(&mut slot);
            let storage = stage.storage;
            super::roll_tests::reset();
            let sent = Cell::new(false);
            let withdrawn_at = Rc::new(Cell::new(None::<usize>));
            let medium_at = Rc::new(Cell::new(None::<usize>));
            let (marked, medium_marked) = (withdrawn_at.clone(), medium_at.clone());
            let marking = registry.clone();
            BOUNDARY.with(|cell| {
                *cell.borrow_mut() = Some(Box::new(move || {
                    marked.set(Some(crate::host::fencer_tests::commands(&marking).len()));
                    medium_marked.set(Some(marking.borrow().medium));
                }));
            });
            let (sent_at, sends_after) = (Cell::new(None::<u64>), Cell::new(None::<u64>));
            let closed_after = Cell::new(None::<bool>);
            let status = Cell::new(None);
            let last_entry = Cell::new(None);
            let rolling_entry = Cell::new(None);
            let resumed_for = Cell::new(0);
            let (carried_at, delivered_after) = (Cell::new(None::<u64>), Cell::new(None::<usize>));
            let live = std::cell::RefCell::new(Vec::new());
            let held = Cell::new((0_u32, true));
            let views_while_held = Cell::new(0_u64);
            let (drained, transfer_entry) = (Cell::new(false), Cell::new(None));
            let admission_open = Cell::new(false);
            let frozen = Cell::new(None::<u64>);
            let gets_down = Cell::new((0_u64, 0_u64));
            let gets = Cell::new((0_u64, 0_u64));
            let ended = |hit: bool| {
                let (hits, others) = gets.get();
                gets.set((hits + u64::from(hit), others + u64::from(!hit)));
            };
            let probing = (
                stage.rounds.control.clone(),
                stage.store.clone(),
                stage.registry.clone(),
            );
            let (received_at, resumed_at) = (Cell::new(None::<u64>), Cell::new(None::<u64>));
            let resumed_on = Cell::new(None::<ShardRecord>);
            let sessions = Cell::new((None::<u64>, None::<u64>));
            let filled = Cell::new(None::<bool>);
            let mut filling: super::tests::Filling<'_> = None;
            let mut filling_large: super::tests::Filling<'_> = None;
            LARGE_FILLED.set(None);
            LARGE_REFUSED.set(None);
            GATED_TURNS.set(0);
            let volume_clock = stage.clock.clone();
            let mut clocked = None;
            let keys_on = GETS_ON.with(|keys| keys.borrow().clone());
            let mut gets_on = super::capture_tests::GetRun::new(&keys_on);
            let (served, _) = stage.serve_until(
                |rounds, turn, stop| {
                    rounds.skip.set(rounds.skip.get() + PAUSED_US.take());
                    let reads = CLOCK_READS.with(Cell::get);
                    if let Some(reading) = reads.filter(|_| reads != clocked) {
                        volume_clock.queue(&[reading]);
                    }
                    clocked = reads;
                    let asks_on =
                        super::roll_tests::resumed_reason().is_some() && !keys_on.is_empty();
                    if super::roll_tests::resumed_reason().is_some() {
                        resumed_for.set(resumed_for.get() + 1);
                        let fills = FILL_AFTER_RESUME.with(Cell::get) && filled.get().is_none();
                        let asks = asks_on && !(live.borrow().is_empty() && gets_on.turn(rounds));
                        if resumed_for.get() > 8 && !fills && !asks && !SERVES_ON.get() {
                            stop.store(true, std::sync::atomic::Ordering::Release);
                        }
                    }
                    if STOP_AT.with(Cell::get).is_some_and(|at| turn >= at) {
                        stop.store(true, std::sync::atomic::Ordering::Release);
                    }
                    if withdrawn_at.get().is_some() && carried_at.get().is_none() {
                        carried_at.set(Some(rounds.carried()));
                    }
                    if let Some(from) = carried_at.get() {
                        // A closed owner receives nothing, so a datagram toward it stays in flight.
                        let toward = crate::host::serve::loop_tests::OWNER_END;
                        let offered =
                            rounds.delivered_since(toward, from) + rounds.in_flight(toward);
                        let most = delivered_after.get().unwrap_or(0).max(offered);
                        delivered_after.set(Some(most));
                    }
                    // Up to two GETs stay live; one the owner leaves unanswered for 20 rounds ends and retires, so
                    // the client keeps asking the withdrawn owner.
                    let down = DOWN.with(Cell::get) || VOLUME_DOWN.with(Cell::get);
                    live.borrow_mut().retain(|&(id, at)| {
                        if let Some(outcome) = rounds.fetched(id, &mut Vec::new()) {
                            let hit = outcome == crate::net::Outcome::Complete;
                            ended(hit);
                            let (hits, unserved) = gets_down.get();
                            match (down, hit) {
                                (true, true) => gets_down.set((hits + 1, unserved)),
                                (true, false) => gets_down.set((hits, unserved + 1)),
                                (false, _) => {}
                            }
                            return false;
                        }
                        if turn >= at + 20 {
                            let mut client = rounds.client.borrow_mut();
                            client.cancel(id);
                            ended(false);
                            if down {
                                let (hits, unserved) = gets_down.get();
                                gets_down.set((hits, unserved + 1));
                            }
                            return !client.retire(id);
                        }
                        true
                    });
                    let active = rounds.client.borrow().state() == crate::net::SessionState::Active;
                    if active && live.borrow().len() < 2 && !asks_on {
                        let n = (turn % 4) as u8 + 1;
                        if let Ok(id) = rounds.try_get(n) {
                            live.borrow_mut().push((id, turn));
                        }
                    }
                },
                |owner, now| {
                    crate::storage::owner_fixture::set_clock(
                        storage,
                        &[Some(super::capture::nanos(now))],
                    );
                    each(&mut slot);
                    let duties = slot.as_mut().expect("the harness keeps its duties");
                    if let Some((due, body)) = LARGE_FILL.get()
                        && LARGE_FILLED.get().is_none()
                        && (filling_large.is_some() || due(duties))
                    {
                        let key = crate::storage::warm_sim::object_key(LARGE);
                        let payload = [&key[..4], &vec![0x5a; body][..]].concat();
                        let large = (LARGE, &payload[..]);
                        let published = super::tests::fill_bytes_until(
                            owner,
                            storage,
                            &mut filling_large,
                            large,
                            u64::MAX,
                        );
                        LARGE_FILLED.set(published.map(|published| published.is_ok()));
                        LARGE_REFUSED.set(published.and_then(Result::err));
                    }
                    let freeze = FREEZE_AT.with(Cell::get);
                    if freeze.is_some()
                        && duties.planned_state() == freeze
                        && frozen.get().is_none()
                    {
                        frozen.set(Some(now));
                    }
                    let hold = HOLD_CLOCK.with(Cell::get);
                    if let (Some(at), true) = (received_at.get(), hold > 0) {
                        let started = super::roll_tests::starts() > 0;
                        frozen.set((hold == 2 || !started).then_some(at));
                    }
                    let now = frozen.get().unwrap_or(now);
                    drained.set(drained.get() || owner.draining().is_some());
                    if VOLUME_GATE.with(Cell::get) == 0
                        && duties.planned_state().is_some()
                        && GATED.with(Cell::get)
                    {
                        VOLUME_GATE.with(|cell| cell.set(1));
                    }
                    if duties.open() == super::Open::Opened
                        && !sent.get()
                        && deliver(duties.roll_active())
                        && let Some(read) = duties.read.as_ref()
                    {
                        duties.deliver(&request(read.value()));
                        sent.set(true);
                        received_at.set(Some(now));
                        sessions.set((owner.session_epoch(crate::net::PeerId(0)), None));
                    }
                    let resumed = super::roll_tests::resumed_reason().is_some();
                    if let Some((state, outage)) = OUTAGE.with(Cell::get)
                        && !DOWN.with(Cell::get)
                        && !VOLUME_DOWN.with(Cell::get)
                        && !resumed
                        && duties.planned_state() == Some(state)
                    {
                        match outage {
                            // A view is due at once, so a view shows the unreadable volume record before the
                            // certify's acknowledgment arrives.
                            Outage::VolumeUnread => {
                                VOLUME_DOWN.with(|cell| cell.set(true));
                                duties.view_at = 0;
                            }
                            Outage::Fails | Outage::Silent => DOWN.with(|cell| cell.set(true)),
                        }
                        if outage == Outage::Silent {
                            duties.lane.inline_mut().hold();
                        }
                    }
                    let views = duties.views;
                    let busy_turn = BUSY_SEAL.with(|busy| {
                        (busy.borrow().as_ref())
                            .is_some_and(|busy| busy.holds(duties.roll_sealed()))
                    });
                    let gated = duties.roll_sealed() && GATED_TURNS.get() < GATE_SEALED.get();
                    if gated {
                        GATED_TURNS.set(GATED_TURNS.get() + 1);
                    }
                    let exit = match (busy_turn, gated) {
                        (true, _) => storage
                            .with_suffix(|_| duties.turn(owner, now))
                            .expect("the capture mutex"),
                        (false, true) => storage.with_pool_gate_held(|| duties.turn(owner, now)),
                        (false, false) => {
                            let step = STEPS.with(|steps| {
                                let mut steps = steps.borrow_mut();
                                let steps = steps.as_mut()?;
                                steps(duties, received_at.get(), now)
                            });
                            match (step, PAUSE_US.take()) {
                                (Some(value), _) => {
                                    let step = crate::host::turns::TurnTime::Stepped(value);
                                    duties.turn_reading(owner, now, &mut || step)
                                }
                                (None, 0) => duties.turn(owner, now),
                                (None, pause_us) => {
                                    PAUSED_US.set(pause_us);
                                    super::tests::turn_behind_a_pause(duties, owner, now, pause_us)
                                        .0
                                }
                            }
                        }
                    };
                    let asked = duties.roll_seal_asked();
                    BUSY_SEAL.with(|busy| {
                        if let Some(busy) = busy.borrow_mut().as_mut() {
                            busy.after(busy_turn, asked);
                        }
                    });
                    sessions.set((sessions.get().0, owner.session_epoch(crate::net::PeerId(0))));
                    if super::roll_tests::resumed_reason().is_some() && resumed_at.get().is_none() {
                        resumed_at.set(Some(now));
                        resumed_on.set(Some(record_of(&probing.1)));
                        // The outage ends with the resume: the store answers again, and each held completion lands.
                        VOLUME_DOWN.with(|cell| cell.set(false));
                        if DOWN.with(|cell| cell.replace(false)) {
                            duties.lane.inline_mut().release_all();
                        }
                    }
                    if resumed && FILL_AFTER_RESUME.with(Cell::get) && filled.get().is_none() {
                        let payload = [
                            &crate::storage::warm_sim::object_key(FRESH)[..4],
                            &[0x5a; 40][..],
                        ]
                        .concat();
                        let fill = (FRESH, &payload[..]);
                        if let Some(published) =
                            super::step_tests::fill(owner, storage, &mut filling, fill)
                        {
                            filled.set(Some(published.is_ok()));
                        }
                    }
                    PROBE.with(|probe| {
                        if let Some(probe) = probe.borrow_mut().as_mut() {
                            probe(Turn {
                                owner: &mut *owner,
                                duties: &mut *duties,
                                device: &probing.0,
                                store: &probing.1,
                                registry: &probing.2,
                                gets: gets.get(),
                                filled: filled.get(),
                                now,
                            });
                        }
                    });
                    if duties.lane.inline_mut().held() > 0 && !DOWN.with(Cell::get) {
                        views_while_held.set(views_while_held.get() + duties.views - views);
                        let (turns, outstanding) = held.get();
                        let outstanding = outstanding
                            && exit.is_none()
                            && matches!(
                                owner.transfer(),
                                Some(crate::net::Handoff::Outstanding { .. })
                            );
                        held.set((turns + 1, outstanding));
                        if turns + 1 >= HOLD_TRANSFER.with(Cell::get) {
                            duties.lane.inline_mut().release_all();
                        }
                    }
                    if withdrawn_at.get().is_some() && sent_at.get().is_none() {
                        sent_at.set(Some(owner.report().sent));
                        closed_after.set(Some(owner.blockers().is_none_or(|held| !held.open)));
                    }
                    if let Some(at) = sent_at.get() {
                        sends_after.set(Some(owner.report().sent - at));
                    }
                    let crash = CRASH_AT.with(Cell::get);
                    if crash.is_some() && duties.planned_state() == crash {
                        return Some(Exit::Rerun(crate::host::Rerun::Unwound));
                    }
                    admission_open.set(owner.draining().is_none());
                    let entry = owner.report_entry(now, &duties.observed());
                    status.set(entry.and_then(|entry| entry.exit).map(|exit| exit.status));
                    if let Some(exit) = entry.and_then(|entry| entry.exit) {
                        MARKS.with(|marks| {
                            let mut marks = marks.borrow_mut();
                            if marks.last() != Some(&exit) {
                                marks.push(exit);
                            }
                        });
                    }
                    last_entry.set(entry);
                    if duties.roll_active() && rolling_entry.get().is_none() {
                        rolling_entry.set(entry.map(|entry| (entry.roll_due, entry.roll_active)));
                    }
                    if owner.transfer().is_some() && transfer_entry.get().is_none() {
                        transfer_entry.set(entry.map(|entry| (entry.roll_due, entry.roll_active)));
                    }
                    exit
                },
            );
            BOUNDARY.with(|cell| cell.borrow_mut().take());
            let commands = crate::host::fencer_tests::commands(&stage.registry).len();
            Requested {
                exit: served.exit,
                returned: (served.teardown.as_ref().ok()).map(|shutdown| shutdown.proof),
                record: record_of(&stage.store),
                volume: (stage.store.clone(), stage.media.clone()),
                registry: stage.registry.clone(),
                commands_after: withdrawn_at.get().map(|at| commands - at),
                medium_after: (medium_at.get()).map(|at| stage.registry.borrow().medium - at),
                sends_after: sends_after.get(),
                closed_after: closed_after.get(),
                delivered_after: delivered_after.get(),
                held: held.get(),
                views_while_held: views_while_held.get(),
                drained: drained.get(),
                admission_open: admission_open.get(),
                transfer_entry: transfer_entry.get(),
                status: status.get(),
                entry: last_entry.get(),
                started: super::roll_tests::started_kind(),
                resumed: super::roll_tests::resumed_reason(),
                rolling_entry: rolling_entry.get(),
                gets_down: gets_down.get(),
                received_at: received_at.get(),
                resumed_at: resumed_at.get(),
                session_kept: {
                    let (first, last) = sessions.get();
                    first.is_some() && first == last
                },
                filled: filled.get(),
                served_on: gets_on.done,
                resumed_on: resumed_on.get(),
            }
        },
    )
}

/// The object the harness fills after a resume, which no warm object and no cycle key names.
const FRESH: u8 = 77;

const LARGE: u8 = 78;

type Due = fn(&TestDuties<'_>) -> bool;

/// [`standby_serves_exactly`] for the warm volume's objects.
fn standby_serves(left: &Requested) -> Result<(), String> {
    standby_serves_exactly(left, super::step_tests::warm_objects())
}

/// Runs the standby's tenure over what `requested` left, its restart and its serve of exactly `held` over the keys of
/// [`KEYS`](super::step_tests::KEYS): each object of `held` is served with its bytes and each other of those keys
/// answers missing. `Err` names an object of `held` outside those keys, the first object or step of the serving tenure
/// that failed, or the count of the answers where that tenure ended clean ahead of the last key. A refused restart and
/// a bring-up that ends short of `Live` panic in the harness.
fn standby_serves_exactly(
    left: &Requested,
    mut held: super::step_tests::Held,
) -> Result<(), String> {
    use super::step_tests::{Choices, KEYS, Reached, run_cycle_as};
    if let Some(n) = held.keys().find(|n| !KEYS.contains(n)) {
        return Err(format!("object {n}: held outside the keys {KEYS:?}"));
    }
    let (mut choices, mut reached) = (Choices::of(1), Reached::default());
    crate::host::serve::tests::inline(|| {
        run_cycle_as(
            (
                crate::host::recover_tests::Identity::standby(),
                left.registry.clone(),
            ),
            left.volume.clone(),
            (&mut held, &mut choices, &mut reached),
            None,
        )
    })?;
    match reached.checks {
        judged if judged == KEYS.count() as u64 => Ok(()),
        judged => Err(format!("the standby answered for {judged} of {KEYS:?}")),
    }
}

/// NoEmissionAfterTransfer and TransferNamesStandby: an accepted transfer request withdraws the serving tenure,
/// which issues no reservation command and sends the client no datagram from its withdrawal on, while the client
/// keeps sending GETs. The transfer commits the record naming the standby C owner at `E + 1` with no standby, the
/// incarnation ends `Stopped` with the tracked exit `exited`, and C's restart then serves every warm object.
#[test]
fn an_accepted_transfer_stops_emitting_at_the_withdrawal_and_its_standby_serves_the_cut() {
    let before = record_of(&warm().0);
    let left = holding(HELD_TURNS, || {
        requested(
            (warm(), transfer_request, at_open),
            Answer::Commit,
            super::roll_tests::deadline(),
            |_| {},
        )
    });
    let c = crate::failover::takeover::tests::c_host();
    assert_eq!(left.exit, Exit::Stopped);
    assert_eq!(
        left.started,
        Some(crate::failover::planned::ExitKind::Transfer { target: c })
    );
    assert_eq!(
        (left.record.owner, left.record.standby, left.record.attempts),
        (c, None, before.attempts + 2)
    );
    assert_eq!(
        (left.commands_after, left.medium_after, left.sends_after),
        (Some(0), Some(0), Some(0)),
        "no reservation command, medium command or frame after the withdrawal"
    );
    assert_eq!(
        left.closed_after,
        Some(true),
        "the owner closed in the turn of its withdrawal"
    );
    assert!(
        left.delivered_after.is_some_and(|delivered| delivered > 0),
        "the client sent the withdrawn owner a GET"
    );
    assert_eq!(
        left.held,
        (HELD_TURNS, true),
        "each turn with the transfer's completion held polled on with the handoff outstanding"
    );
    assert_eq!(
        left.views_while_held, 0,
        "no View is submitted ahead of the waiting transfer"
    );
    assert_eq!(
        left.status,
        Some(crate::failover::report::ExitStatus::Exited)
    );
    standby_serves(&left).unwrap_or_else(|failure| panic!("{failure}"));
}

/// The owner turns the no-emission tests hold the transfer's completion for.
const HELD_TURNS: u32 = 12;

/// A transfer whose reply is lost: the withdrawn owner stays withdrawn, submits a view and reads the record from a
/// view sent after the outcome. When the write committed the record names C at `E + 1` and the owner ends `Deposed`
/// with its exit `exited`, and C's restart serves the cut; when it did not, the record still names this tenure and the
/// owner ends in one same-host restart, `restarting` for an unknown transfer, and nothing else moved.
#[test]
fn an_unknown_transfer_ends_in_the_exit_or_one_restart_by_the_record_it_reads() {
    use crate::failover::report::{ExitStatus, Restart};
    let before = record_of(&warm().0);
    let c = crate::failover::takeover::tests::c_host();
    for commit in [true, false] {
        let left = requested(
            (warm(), transfer_request, at_open),
            Answer::Unknown { commit },
            super::roll_tests::deadline(),
            |_| {},
        );
        assert_eq!(
            (left.commands_after, left.medium_after, left.sends_after),
            (Some(0), Some(0), Some(0)),
            "{commit}"
        );
        if commit {
            assert_eq!(left.exit, Exit::Deposed);
            assert_eq!(
                (left.record.owner, left.record.attempts),
                (c, before.attempts + 2)
            );
            assert_eq!(left.status, Some(ExitStatus::Exited));
            standby_serves(&left).unwrap_or_else(|failure| panic!("{failure}"));
        } else {
            assert_eq!(left.exit, Exit::Rerun(crate::host::Rerun::Planned));
            assert_eq!(
                (left.record.owner, left.record.standby, left.record.attempts),
                (before.owner, before.standby, before.attempts + 1)
            );
            assert_eq!(
                left.status,
                Some(ExitStatus::Restarting(Restart::TransferUnknown))
            );
        }
    }
}

#[test]
fn a_withdrawn_owner_cut_off_behind_its_committed_transfer_reports_its_planned_exit_until_it_is_stopped()
 {
    use crate::failover::planned::State as PlannedState;
    use crate::failover::report::{ExitStatus, Withdrawal};
    use crate::failover::rollout::grade::in_progress;
    const STOP: u64 = 3_000;
    let before = record_of(&warm().0);
    let own = ShardRecord {
        attempts: before.attempts + 1,
        ..before
    };
    OUTAGE.with(|cell| cell.set(Some((PlannedState::Withdrawn, Outage::Fails))));
    let mut withdrawn = 0_u64;
    let left = with_cell(&STOP_AT, Some(STOP), || {
        requested_with(
            (warm(), transfer_request, at_open),
            Answer::Unknown { commit: true },
            Built::BOTH,
            super::roll_tests::deadline(),
            |_| {},
            |slot| {
                let state = slot.as_ref().and_then(TestDuties::planned_state);
                withdrawn += u64::from(state == Some(PlannedState::Withdrawn));
            },
        )
    });
    OUTAGE.with(|cell| cell.set(None));
    DOWN.with(|cell| cell.set(false));
    assert_eq!(left.exit, Exit::Stopped);
    assert!(withdrawn + 50 > STOP, "{withdrawn} turns withdrawn");
    let c = crate::failover::takeover::tests::c_host();
    let moved = (left.record.owner, left.record.attempts);
    assert_eq!(moved, (c, own.attempts + 1));
    assert_eq!((left.commands_after, left.sends_after), (Some(0), Some(0)));
    let entry = left.entry.expect("the withdrawn owner's entry");
    let exit = entry.exit.expect("the request's exit");
    assert_eq!(exit.status, ExitStatus::Withdrawn);
    assert_eq!(entry.withdrawal, Some(Withdrawal::Planned));
    let tenure = (entry.tenure).map(|(generation, epoch)| (generation, epoch.get()));
    assert_eq!(tenure, Some((own.generation, own.attempts * 2)));
    assert_eq!(in_progress(&entry, own.owner, |_| Some(&own)), Some(exit));
    assert_eq!(in_progress(&entry, own.owner, |_| Some(&left.record)), None);
}

/// A transfer that fails its version condition, because another writer moved the record's version at the same
/// tenure, ends in one same-host restart with the exit `restarting` for a refused transfer; the record keeps this
/// tenure and its standby.
#[test]
fn a_refused_transfer_ends_in_one_same_host_restart() {
    use crate::failover::report::{ExitStatus, Restart};
    let before = record_of(&warm().0);
    let left = requested(
        (warm(), transfer_request, at_open),
        Answer::Moved,
        super::roll_tests::deadline(),
        |_| {},
    );
    assert_eq!(left.exit, Exit::Rerun(crate::host::Rerun::Planned));
    assert_eq!(
        (left.record.owner, left.record.standby, left.record.attempts),
        (before.owner, before.standby, before.attempts + 1)
    );
    assert_eq!(
        left.status,
        Some(ExitStatus::Restarting(Restart::TransferRefused))
    );
    assert_eq!(
        (left.commands_after, left.medium_after, left.sends_after),
        (Some(0), Some(0), Some(0))
    );
}

/// A transfer whose lane refuses the transfer's submit at the withdrawal, as a lane with `DEPTH` jobs outstanding
/// does: the withdrawn tenure issues no write, keeps its standby gate and ends in its one same-host restart with
/// the exit `restarting` for a refused transfer; the record keeps this owner and its standby.
#[test]
fn a_transfer_whose_lane_refuses_its_submit_issues_no_write_and_restarts_once() {
    use crate::failover::report::{ExitStatus, Restart};
    let before = record_of(&warm().0);
    REFUSE_TRANSFER.set(true);
    let gate_home = std::rc::Rc::new(Cell::new(false));
    let seen = gate_home.clone();
    let left = probed(
        move |turn| seen.set(turn.duties.standby.is_some()),
        || {
            requested(
                (warm(), transfer_request, at_open),
                Answer::Commit,
                super::roll_tests::deadline(),
                |_| {},
            )
        },
    );
    assert!(!REFUSE_TRANSFER.take(), "the lane refused the one submit");
    assert!(gate_home.get(), "the refused job's gate is home");
    assert_eq!(left.exit, Exit::Rerun(crate::host::Rerun::Planned));
    assert_eq!(
        (left.record.owner, left.record.standby, left.record.attempts),
        (before.owner, before.standby, before.attempts + 1)
    );
    assert_eq!(
        left.status,
        Some(ExitStatus::Restarting(Restart::TransferRefused))
    );
}

/// Returns the warm volume's linked statuses in publication order.
fn published_statuses(request: Request, answer: Answer) -> Vec<crate::host::link::Status> {
    use crate::host::link::Link;
    let link: &'static Link = Box::leak(Box::default());
    let statuses = std::cell::RefCell::new(Vec::new());
    let take = || statuses.borrow_mut().extend(link.status.take());
    requested_with(
        (warm(), request, at_open),
        answer,
        Built::BOTH,
        super::roll_tests::deadline(),
        |slot| {
            let duties = slot.take().unwrap().linked(super::Linked {
                link,
                run: crate::host::link::tests::run(7),
                status_us: super::tests::TEST_VIEW_US,
                recovery: Some(crate::failover::report::RecoveryStatus::NO_ATTEMPT),
                ended: None,
            });
            *slot = Some(duties);
        },
        |_| take(),
    );
    take();
    statuses.into_inner()
}

/// After the first status with an entry, every later status carries one.
pub(crate) fn published(
    request: Request,
    answer: Answer,
) -> Vec<crate::failover::report::VolumeEntry> {
    // The serving loop ends a tenure whose duty unwinds as `Rerun(Unwound)`, so the statuses are judged here, after
    // the tenure, where a failed assertion fails the test.
    let mut entries = Vec::new();
    for status in published_statuses(request, answer) {
        assert!(
            status.entry.is_some() || entries.is_empty(),
            "a status after the first entry carries one"
        );
        entries.extend(status.entry);
    }
    entries
}

fn step(status: crate::failover::report::ExitStatus) -> u8 {
    use crate::failover::report::ExitStatus;
    match status {
        ExitStatus::Received => 0,
        ExitStatus::Draining => 1,
        ExitStatus::Withdrawn => 2,
        ExitStatus::Waiting => 3,
        ExitStatus::Exited
        | ExitStatus::Overtaken
        | ExitStatus::Resumed(_)
        | ExitStatus::Restarting(_) => 4,
    }
}

/// Returns the first index where an exit request steps back within one run, tenure and operation.
fn stepped_back(statuses: &[crate::host::link::Status]) -> Option<usize> {
    let of = |status: &crate::host::link::Status| {
        let exit = status.entry?.exit?;
        Some((
            (status.run(), status.tenure, exit.operation),
            step(exit.status),
        ))
    };
    (1..statuses.len()).find(|&at| {
        let Some((key, now)) = of(&statuses[at]) else {
            return false;
        };
        let ahead = statuses[..at].iter().filter_map(of);
        ahead.filter(|(of, _)| *of == key).any(|(_, was)| was > now)
    })
}

#[test]
fn the_samples_of_an_exit_request_reach_the_link_in_the_order_of_its_steps() {
    let histories = [
        (
            "a refused transfer",
            transfer_request as Request,
            Answer::Moved,
        ),
        (
            "a lost reply that committed nothing",
            transfer_request,
            Answer::Unknown { commit: false },
        ),
        (
            "a lost reply that committed",
            transfer_request,
            Answer::Unknown { commit: true },
        ),
        ("a requested restart", restart_request, Answer::Commit),
    ];
    for (name, request, answer) in histories {
        let statuses = published_statuses(request, answer);
        let steps: Vec<u8> = (statuses.iter())
            .filter_map(|status| status.entry?.exit)
            .map(|exit| step(exit.status))
            .collect();
        assert_eq!(stepped_back(&statuses), None, "{name}: {steps:?}");
        assert_eq!(steps.last(), Some(&4), "{name}: {steps:?}");
        assert!(steps[0] < 4, "{name}: {steps:?}");
        let earlier = statuses[statuses.len() - steps.len()];
        let replayed = [&statuses[..], &[earlier]].concat();
        assert_eq!(stepped_back(&replayed), Some(statuses.len()), "{name}");
    }
}

/// `exit-restarting`, its planned-exit labels: the statuses a tenure publishes after a transfer the store refuses,
/// after a transfer whose reply is lost and whose write did not commit, and after an accepted restart request end in
/// the exit `restarting` for a refused transfer, an unknown transfer and a planned restart, three labels the row's
/// condition names, and each history fires the row once. The refused transfer's value is the row's shared control.
/// The transfer whose lost reply committed publishes no `restarting` status and ends `exited`, the row's clean value,
/// and the row stays silent on its history.
#[test]
fn the_planned_exit_outcomes_give_the_restarting_labels_and_a_committed_transfer_its_twin() {
    use crate::failover::report::alarm_tests::{controls, fired_on_entries, signal_on_entry};
    use crate::failover::report::{ExitStatus, Restart};
    let restarting = [
        (
            published(transfer_request, Answer::Moved),
            Restart::TransferRefused,
            "restarting-transfer-refused",
        ),
        (
            published(transfer_request, Answer::Unknown { commit: false }),
            Restart::TransferUnknown,
            "restarting-transfer-unknown",
        ),
        (
            published(restart_request, Answer::Commit),
            Restart::Planned,
            "restarting-planned",
        ),
    ];
    assert_eq!(
        controls::exit_restarting().fault,
        ExitStatus::Restarting(restarting[0].1)
    );
    for (entries, restart, label) in restarting {
        let last = *entries.last().expect("a published status");
        let status = last.exit.map(|exit| exit.status);
        assert_eq!(status, Some(ExitStatus::Restarting(restart)), "{label}");
        let sealed = crate::host::agent::tests::sealed_behind(last);
        let history = [entries, sealed[1..].to_vec()].concat();
        assert_eq!(
            signal_on_entry("exit-restarting", sealed[1]),
            *label,
            "{label}"
        );
        let tickets = usize::from(restart != Restart::Planned);
        assert_eq!(
            fired_on_entries("exit-restarting", &history),
            tickets,
            "{label}"
        );
    }
    let exited = published(transfer_request, Answer::Unknown { commit: true });
    let status = exited
        .last()
        .and_then(|entry| entry.exit)
        .map(|exit| exit.status);
    assert_eq!(
        status,
        Some(controls::exit_restarting().clean),
        "exit-restarting"
    );
    let last = *exited.last().expect("a published status");
    let sealed = crate::host::agent::tests::sealed_behind(last);
    let history = [exited, sealed[1..].to_vec()].concat();
    assert_eq!(
        fired_on_entries("exit-restarting", &history),
        0,
        "{history:?}"
    );
}

/// A transfer at whose withdrawal another cause has already withdrawn the authority, here a recorded force detach:
/// the planned withdrawal finds the authority withdrawn for that cause, the driver issues no transfer and ends the
/// tenure as the earlier cause decides, with the flip it requests; the record keeps this owner.
#[test]
fn an_earlier_withdrawal_at_the_transfer_s_withdrawal_issues_no_transfer() {
    let before = record_of(&warm().0);
    let cause = crate::failover::serving::Cause::ForceDetach;
    WITHDRAWN_FIRST.with(|cell| cell.set(Some(cause)));
    let left = requested(
        (warm(), transfer_request, at_open),
        Answer::Commit,
        super::roll_tests::deadline(),
        |_| {},
    );
    WITHDRAWN_FIRST.with(|cell| cell.set(None));
    let tenure = crate::failover::retire::Target {
        attempts: before.attempts + 1,
        ..crate::failover::retire::Target::of(&before)
    };
    assert_eq!(left.exit, Exit::Retire(tenure), "the force detach's flip");
    assert_eq!(
        (left.record.owner, left.record.standby, left.record.attempts),
        (before.owner, before.standby, before.attempts + 1),
        "no transfer was written"
    );
}

/// A requested restart at whose withdrawal a force detach already withdrew the authority: the exit
/// is the force detach's flip, and the tracked request reads no `restarting` status, so the status the tracker
/// observed for the earlier cause stands.
#[test]
fn an_earlier_withdrawal_at_a_requested_restart_records_no_restarting_status() {
    use crate::failover::report::ExitStatus;
    let before = record_of(&warm().0);
    let cause = crate::failover::serving::Cause::ForceDetach;
    WITHDRAWN_FIRST.with(|cell| cell.set(Some(cause)));
    let left = requested(
        (warm(), restart_request, at_open),
        Answer::Commit,
        super::roll_tests::deadline(),
        |_| {},
    );
    WITHDRAWN_FIRST.with(|cell| cell.set(None));
    let tenure = crate::failover::retire::Target {
        attempts: before.attempts + 1,
        ..crate::failover::retire::Target::of(&before)
    };
    assert_eq!(left.exit, Exit::Retire(tenure), "the force detach's flip");
    assert!(
        !matches!(left.status, Some(ExitStatus::Restarting(_))),
        "{:?}",
        left.status
    );
}

/// A deploy restart: an accepted request of kind `Restart` drains, publishes, certifies and withdraws for
/// `Cause::Planned`, issues no transfer and ends `Rerun(Planned)` with the exit `restarting` for a planned restart.
/// The record keeps its owner, standby and generation, and the next incarnation's restart runs at `E + 1` and serves
/// every warm object.
#[test]
fn an_accepted_restart_request_restarts_once_with_owner_and_standby_unchanged() {
    use super::step_tests::{Choices, Reached, cycle, warm_objects};
    use crate::failover::report::{ExitStatus, Restart};
    let before = record_of(&warm().0);
    let left = requested(
        (warm(), restart_request, at_open),
        Answer::Commit,
        super::roll_tests::deadline(),
        |_| {},
    );
    assert_eq!(left.exit, Exit::Rerun(crate::host::Rerun::Planned));
    assert_eq!(
        left.started,
        Some(crate::failover::planned::ExitKind::Restart)
    );
    assert_eq!(left.status, Some(ExitStatus::Restarting(Restart::Planned)));
    let kept = |record: &ShardRecord| (record.generation, record.owner, record.standby);
    assert_eq!(kept(&left.record), kept(&before));
    assert_eq!(left.record.attempts, before.attempts + 1);
    let mut held = warm_objects();
    let (mut choices, mut reached) = (Choices::of(3), Reached::default());
    let (volume, _, _) = crate::host::serve::tests::inline(|| {
        cycle(left.volume.clone(), &mut held, &mut choices, &mut reached)
    })
    .unwrap_or_else(|failure| panic!("{failure}"));
    assert_eq!(kept(&record_of(&volume.0)), kept(&before));
    assert_eq!(record_of(&volume.0).attempts, before.attempts + 2);
}

/// The intake uses the activated session's owner as the addressee when decoding requests.
#[test]
fn a_request_sealed_for_the_session_owner_is_accepted_whatever_host_the_records_name() {
    let before = record_of(&warm().0);
    let other = crate::failover::takeover::tests::c_host();
    assert_ne!(before.owner, other);
    let cases = [
        (transfer_request as Request, Exit::Stopped),
        (restart_request, Exit::Rerun(crate::host::Rerun::Planned)),
    ];
    for (request, ending) in cases {
        bindings();
        let left = requested(
            (warm(), request, at_open),
            Answer::Commit,
            super::roll_tests::deadline(),
            |duties| duties.records.holder.host = other,
        );
        assert_eq!(bindings().first(), Some(&Binding::Accept), "{ending:?}");
        assert_eq!(left.exit, ending);
    }
}

#[test]
fn a_request_that_fails_before_the_withdrawal_resumes_in_place_with_e_unchanged() {
    use crate::failover::report::{ExitStatus, Resume};
    let unnamed = warm();
    crate::failover::takeover::tests::designate(&unnamed.0, None);
    let before = record_of(&unnamed.0);
    let renamed = warm();
    crate::failover::takeover::tests::designate(&renamed.0, Some(other_standby()));
    let rows: [(Volume, Request, crate::failover::planned::Deadline, Resume); 3] = [
        (
            unnamed,
            restart_request,
            super::roll_tests::deadline(),
            Resume::Store,
        ),
        (
            renamed,
            late_transfer,
            super::roll_tests::deadline(),
            Resume::Standby,
        ),
        (
            warm(),
            transfer_request,
            crate::failover::planned::Deadline::new(1).unwrap(),
            Resume::Deadline,
        ),
    ];
    for (volume, request, deadline, reason) in rows {
        let left = requested((volume, request, at_open), Answer::Commit, deadline, |_| {});
        assert_eq!(
            left.exit,
            Exit::Stopped,
            "{reason:?}: the tenure kept serving to the stop"
        );
        assert_eq!(left.resumed, Some(reason));
        assert_eq!(left.status, Some(ExitStatus::Resumed(reason)));
        assert!(left.admission_open, "{reason:?}: admission reopened");
        assert_eq!(
            left.started.is_some(),
            reason != Resume::Deadline,
            "{reason:?}: only a request past its first view starts a machine"
        );
        assert_eq!(
            left.record.attempts,
            before.attempts + 1,
            "{reason:?}: no E consumed"
        );
        assert_eq!(left.record.owner, before.owner);
    }
}

#[test]
fn a_designation_of_another_standby_behind_an_accepted_transfer_resumes_it_before_the_withdrawal() {
    use crate::failover::report::{ExitStatus, Resume};
    let volume = warm();
    let store = volume.0.clone();
    let before = record_of(&store);
    let mut renamed = false;
    let left = requested_with(
        (volume, transfer_request, at_open),
        Answer::Commit,
        Built::BOTH,
        super::roll_tests::deadline(),
        |_| {},
        |_| {
            if !renamed && last_bound() == Some(Binding::Accept) {
                crate::failover::takeover::tests::designate(&store, Some(other_standby()));
                renamed = true;
            }
        },
    );
    assert!(renamed, "the transfer was accepted");
    assert_eq!(
        left.exit,
        Exit::Stopped,
        "the tenure kept serving to the stop"
    );
    let resumed = left.resumed.expect("the exit resumed in place");
    assert!(
        matches!(resumed, Resume::Store | Resume::Standby),
        "{resumed:?}"
    );
    assert_eq!(left.status, Some(ExitStatus::Resumed(resumed)));
    assert!(left.admission_open && left.commands_after.is_none());
    assert_eq!(
        (left.record.owner, left.record.attempts, left.record.standby),
        (before.owner, before.attempts + 1, Some(other_standby()))
    );
}

/// REQUEST-START: an accepted request keeps the cap in force at its acceptance. A later
/// [`super::Duties::requesting`] call between acceptance and submission of the next view sets the cap for later
/// requests: a transfer and a restart accepted under the long cap drain after the cap drops to 1 microsecond, and
/// the same requests accepted under the 1 microsecond cap resume directly with `Resume::Deadline` after the cap rises.
#[test]
fn a_later_requesting_call_leaves_the_cap_of_an_accepted_request() {
    use crate::failover::planned::Deadline;
    use crate::failover::report::{ExitStatus, Resume};
    let (long, short) = (super::roll_tests::deadline(), Deadline::new(1).unwrap());
    let requests: [(Request, &str); 2] =
        [(transfer_request, "transfer"), (restart_request, "restart")];
    for (request, kind) in requests {
        for (accepted, later) in [(long, short), (short, long)] {
            let mut swapped = false;
            let left = requested_with(
                (warm(), request, at_open),
                Answer::Commit,
                Built::BOTH,
                accepted,
                |_| {},
                |slot| {
                    if !swapped && last_bound() == Some(Binding::Accept) {
                        assert_eq!(
                            super::roll_tests::starts(),
                            0,
                            "{kind}: swapped before the start"
                        );
                        let duties = slot.take().unwrap().requesting(key(), later);
                        *slot = Some(duties);
                        swapped = true;
                    }
                },
            );
            assert!(swapped, "{kind}: the request was accepted");
            let label = format!("{kind} accepted under {accepted:?}, later cap {later:?}");
            if accepted == long {
                assert!(left.started.is_some(), "{label}: the machine started");
                assert!(left.drained, "{label}: the exit drained");
                assert_ne!(left.resumed, Some(Resume::Deadline), "{label}");
            } else {
                assert_eq!(left.started, None, "{label}: no machine started");
                assert!(!left.drained, "{label}: no drain stage");
                assert_eq!(
                    left.status,
                    Some(ExitStatus::Resumed(Resume::Deadline)),
                    "{label}"
                );
            }
        }
    }
}

/// ONE-LEDGER: a request that meets a running roll is refused `Busy` and starts nothing; the roll ends the tenure in
/// its restart. The same request delivered to duties with no roll running is accepted and transfers the shard, so
/// the refusal comes from the running roll.
#[test]
fn a_request_during_a_roll_is_refused_busy_and_starts_nothing() {
    let left = requested(
        (warm(), transfer_request, |rolling| rolling),
        Answer::Commit,
        super::roll_tests::deadline(),
        |duties| duties.roll_due = true,
    );
    assert_eq!(last_bound(), Some(Binding::Busy));
    assert!(matches!(
        left.started,
        Some(crate::failover::planned::ExitKind::Roll { .. })
    ));
    assert_eq!(left.exit, Exit::Rerun(crate::host::Rerun::Planned));
    assert_eq!(left.record.owner, record_of(&warm().0).owner);

    let left = requested(
        (warm(), transfer_request, |_| true),
        Answer::Commit,
        super::roll_tests::deadline(),
        |_| {},
    );
    assert_eq!(last_bound(), Some(Binding::Accept));
    assert_eq!(left.exit, Exit::Stopped);
}

#[test]
fn a_request_behind_the_withdrawal_binds_not_serving_ahead_of_busy() {
    let mut sent = false;
    let left = holding(HELD_TURNS, || {
        requested_with(
            (warm(), transfer_request, at_open),
            Answer::Commit,
            Built::BOTH,
            super::roll_tests::deadline(),
            |_| {},
            |slot| {
                let duties = slot.as_mut().expect("the harness keeps its duties");
                let withdrawn =
                    duties.planned_state() == Some(crate::failover::planned::State::Withdrawn);
                if withdrawn && !sent {
                    let own = ShardRecord {
                        attempts: record_of(&warm().0).attempts + 1,
                        ..record_of(&warm().0)
                    };
                    duties.deliver(&sealed(&own, Kind::Restart, 2));
                    sent = true;
                }
            },
        )
    });
    assert!(
        sent,
        "the transfer's completion was held behind the withdrawal"
    );
    assert_eq!(bindings(), [Binding::Accept, Binding::NotServing]);
    assert_eq!(super::roll_tests::starts(), 1);
    assert_eq!(left.exit, Exit::Stopped);
    assert_eq!(left.held, (HELD_TURNS, true));
}

/// Control: a transfer submitted with the authority still serving keeps its device running after the transfer write:
/// its serving Reports reach the reservation, so the no-emission check `commands_after == 0` fails.
#[test]
fn control_an_owner_that_emits_after_its_transfer_fails_the_no_emission_check() {
    let left = with_plant(Plant::EmitAfterTransfer, || {
        holding(HELD_TURNS, || {
            requested(
                (warm(), transfer_request, at_open),
                Answer::Commit,
                super::roll_tests::deadline(),
                |_| {},
            )
        })
    });
    assert!(
        left.commands_after.is_some_and(|commands| commands > 0),
        "the planted owner issued a reservation command after its transfer write"
    );
    assert!(
        left.sends_after.is_some_and(|sends| sends > 0),
        "the planted owner answered a client after its transfer write"
    );
    assert!(
        left.medium_after.is_some_and(|medium| medium > 0),
        "the planted owner read the medium for a client after its transfer write"
    );
}

/// Control: under the driver's switch that reopens admission at the machine's withdrawal step and transfers 40 turns
/// later, the tenure acknowledges mutations after the seal, past the end the certify named: seed 1's cycle fails its
/// cut check, which compares the settled durable end it reads on the turn the transfer exits with the end the
/// certified record names, `over a record certifying`.
#[test]
fn control_a_mutation_acknowledged_after_the_seal_fails_the_cut_check() {
    let failure = with_plant(Plant::MutationsAfterSeal, || handed_over(1))
        .expect_err("a mutation after the seal moved the durable end past the certified one");
    assert!(failure.contains("over a record certifying"), "{failure}");
    handed_over(1).unwrap_or_else(|failure| panic!("the unplanted seed passes: {failure}"));
}

/// The standby's restart over the reservation a committed transfer left, with the predecessor's registration kept
/// or, in the control, removed at its exit as a release would remove it. Kept, the restart returns a tenure; removed,
/// nobody holds at Report #1, the restart refuses `Unheld`, issues no command after that Report, and the incarnation
/// parks.
#[test]
fn control_a_predecessor_that_releases_its_registration_stops_the_standby_at_report_one() {
    use crate::failover::restart::Check;
    use crate::host::recover::Recovery;
    use crate::host::{Refusal, recover_tests::Identity};
    let restart = |released: bool| {
        let left = requested(
            (warm(), transfer_request, at_open),
            Answer::Commit,
            super::roll_tests::deadline(),
            |_| {},
        );
        assert_eq!(left.exit, Exit::Stopped);
        if released {
            left.registry.borrow_mut().entries.clear();
        }
        let before = crate::host::fencer_tests::commands(&left.registry).len();
        let standby = Identity::standby();
        let (disk, _control) =
            crate::host::serve::tests::host_over(&left.registry, &left.volume.1, standby.pair);
        let arena = crate::storage::gate_fixture::arena_with(16, 9);
        let clock = crate::storage::gate_fixture::Ticking::default();
        let recovery = crate::host::recover_tests::restarted_as(
            standby,
            &left.volume.0,
            (disk, &arena, &clock),
            Box::new(crate::storage::gate_fixture::ZeroClock),
        );
        let exit = match recovery {
            Recovery::Tenure(_) => None,
            Recovery::Ended(ended) => Some(ended.exit),
            Recovery::Waits => panic!("the record names the standby owner"),
        };
        let issued = crate::host::fencer_tests::commands(&left.registry)[before..].to_vec();
        (exit, issued)
    };
    let (kept, _) = restart(false);
    assert_eq!(
        kept, None,
        "the kept registration lets the standby activate"
    );
    let (released, issued) = restart(true);
    assert_eq!(
        released,
        Some(Exit::Refused(Refusal::Restart(Check::Unheld)))
    );
    assert_eq!(issued, ["report"], "no command after Report #1");
}

/// While a roll runs, the owner's report entry, which the published status carries, reads `roll_due` and
/// `roll_active`; the next incarnation's entry reads both clear once its first suffix step sampled the signals.
#[test]
fn a_running_roll_reads_roll_due_and_roll_active_and_the_restarted_tenure_clears_both() {
    use super::step_tests::{NEVER, step_duties};
    let left = requested(
        (warm(), transfer_request, |_| false),
        Answer::Commit,
        super::roll_tests::deadline(),
        |duties| {
            duties.roll_due = true;
        },
    );
    assert_eq!(left.exit, Exit::Rerun(crate::host::Rerun::Planned));
    assert_eq!(left.rolling_entry, Some((Some(true), Some(true))));
    let cleared = crate::host::serve::loop_tests::staged_over_on(
        left.volume,
        left.registry,
        || crate::storage::warm_sim::storage(1),
        |mut stage| {
            let mut duties = step_duties(&stage, Some(super::capture_tests::policy_every(NEVER)))
                .rolling(super::roll_tests::deadline(), 0);
            let read = Cell::new(None);
            stage.serve_until(
                |_, _, stop| {
                    if read.get().is_some() {
                        stop.store(true, std::sync::atomic::Ordering::Release);
                    }
                },
                |owner, now| {
                    let exit = duties.turn(owner, now);
                    if duties.due.is_some() && read.get().is_none() {
                        let entry = owner.report_entry(now, &duties.observed());
                        read.set(entry.map(|entry| (entry.roll_due, entry.roll_active)));
                    }
                    exit
                },
            );
            read.get()
        },
    );
    assert_eq!(cleared, Some((Some(false), Some(false))));
}

/// Seeds `seeds`, each `cycles` tenures of the warm volume's shard between its two recorded hosts, A and C, then one
/// plain tenure. Each tenure draws a planned request: a transfer to the record's standby, after which the standby's
/// restart activates through its lineage arm, or a same-host restart. Before each tenure the reconciler's
/// designation names the other host standby when the record names none. Every tenure first serves exactly the
/// objects the earlier tenures acknowledged and answers missing for every other key; a transfer leaves the record
/// naming the target owner at `E + 1` with no standby, and a restart keeps the owner and the standby. A control's
/// [`FLIP_AT`] puts one object of that expectation back to the warm volume's before the tenure it names: a warm
/// object is kept with its warm bytes, and any other is dropped. A control's [`CERTIFY_PAST`] rewrites the shard
/// record at the withdrawal boundary of the tenure it names. Returns one line per seed and a summary line, or the
/// first mismatch with its seed and cycle.
pub(crate) fn handoff_cycles(
    seeds: std::ops::RangeInclusive<u64>,
    cycles: usize,
) -> Result<Vec<String>, String> {
    use super::roll_tests::Trigger;
    use super::step_tests::{Choices, Reached, run_cycle_as, warm_objects};
    use crate::failover::planned::ExitKind;
    use crate::host::recover_tests::Identity;
    let (a, c) = (Identity::owner(), Identity::standby());
    let mut lines = Vec::new();
    let mut totals = [0_u64; 2];
    let (mut fills, mut removals, mut checks) = (0, 0, 0);
    for seed in seeds.clone() {
        let _run = crate::storage::device::sim::Run::hold(seed);
        let mut choices = Choices::of(seed);
        let mut held = warm_objects();
        let mut reached = Reached::default();
        let mut volume = warm();
        let registry = own_alone();
        let mut drawn = [0_u64; 2];
        for at in 0..=cycles {
            let failed = |failure: String| format!("seed {seed} cycle {at}: {failure}");
            let named = record_of(&volume.0);
            let (owner, other) = if named.owner == c.host {
                (c, a)
            } else {
                (a, c)
            };
            if named.standby.is_none() {
                crate::failover::takeover::tests::designate(&volume.0, Some(other.host));
            }
            let before = record_of(&volume.0);
            let trigger = (at < cycles).then(|| {
                let draw = choices.next(2) as usize;
                drawn[draw] += 1;
                [Trigger::Transfer, Trigger::Requested][draw]
            });
            super::roll_tests::reset();
            if let Some((planted_seed, planted_cycle, n)) = FLIP_AT.with(Cell::get)
                && (planted_seed, planted_cycle) == (seed, at)
            {
                match warm_objects().remove(&n) {
                    Some(warm) => held.insert(n, warm),
                    None => held.remove(&n),
                };
            }
            let certifies_past = CERTIFY_PAST.with(Cell::get) == Some((seed, at));
            if certifies_past {
                let store = volume.0.clone();
                AT_BOUNDARY.with(|cell| {
                    *cell.borrow_mut() = Some(Box::new(move || certify_past(&store)));
                });
            }
            let cycled = run_cycle_as(
                (owner, registry.clone()),
                volume,
                (&mut held, &mut choices, &mut reached),
                trigger,
            );
            if certifies_past {
                AT_BOUNDARY.with(|cell| cell.borrow_mut().take());
            }
            let (next, _, _) = cycled.map_err(failed)?;
            let started = super::roll_tests::started_kind();
            let after = record_of(&next.0);
            let kept = |record: &ShardRecord| (record.generation, record.active);
            let expected = match trigger {
                Some(Trigger::Transfer) => (other.host, None, before.attempts + 2),
                _ => (owner.host, before.standby, before.attempts + 1),
            };
            let wanted = match trigger {
                Some(Trigger::Transfer) => Some(ExitKind::Transfer { target: other.host }),
                Some(_) => Some(ExitKind::Restart),
                None => None,
            };
            if started != wanted
                || kept(&after) != kept(&before)
                || (after.owner, after.standby, after.attempts) != expected
            {
                return Err(failed(format!(
                    "{trigger:?} started {started:?} and moved the record from {before:?} to {after:?}"
                )));
            }
            volume = next;
        }
        lines.push(format!(
            "handoff: seed {seed} cycles {cycles}: every tenure after a planned exit held every acknowledged \
             mutation; transfers {}; restarts {}; fills {}; removals {}; checks {}; identity {:016x}",
            drawn[0], drawn[1], reached.fills, reached.removals, reached.checks, reached.identity
        ));
        for (total, count) in totals.iter_mut().zip(drawn) {
            *total += count;
        }
        fills += reached.fills;
        removals += reached.removals;
        checks += reached.checks;
    }
    lines.push(format!(
        "handoff: {} seeds of {cycles} planned exits; transfers {}; restarts {}; fills {fills}; removals {removals}; \
         checks {checks}",
        seeds.count(),
        totals[0],
        totals[1],
    ));
    Ok(lines)
}

/// Rewrites the stored shard record so that its last suffix certifies one LSN more than it did, with its end raised
/// to hold that LSN.
fn certify_past(store: &crate::storage::store::sim::Shared) {
    crate::failover::takeover::tests::rewrite(store, |record| {
        let mut chain = record.ancestry.as_slice().to_vec();
        let last = chain.last_mut().expect("the record holds a suffix");
        last.certified += 1;
        last.end = last.end.max(last.certified);
        let ancestry = crate::failover::records::Ancestry::new(&chain);
        ShardRecord {
            ancestry: ancestry.expect("the chain keeps its length"),
            ..record
        }
    });
}

#[test]
fn two_seeded_handoff_cycles_hold_every_acknowledged_mutation_across_both_hosts() {
    let lines = crate::host::serve::tests::inline(|| handoff_cycles(1..=2, 3))
        .unwrap_or_else(|failure| panic!("{failure}"));
    assert_eq!(lines, PINNED, "{lines:#?}");
}

#[test]
fn twelve_planned_restarts_and_twelve_transfers_at_a_flush_interval_of_two_milliseconds_hold_every_acknowledged_mutation()
 {
    use super::step_tests::{CYCLE_FLUSH_NS, CYCLE_RESTING};
    CYCLE_RESTING.with(|resting| resting.set(0));
    let lines = with_cell(&CYCLE_FLUSH_NS, Some(2_000_000), || {
        crate::host::serve::tests::inline(|| handoff_cycles(1..=12, 3))
    })
    .unwrap_or_else(|failure| panic!("{failure}"));
    let summary = lines.last().expect("the summary line");
    let count = |word: &str| -> u64 {
        let (_, behind) = summary
            .split_once(word)
            .expect("the summary names the count");
        let digits: String = behind.chars().take_while(char::is_ascii_digit).collect();
        digits.parse().expect("a count")
    };
    let (transfers, restarts) = (count("transfers "), count("restarts "));
    assert!(transfers >= 12 && restarts >= 12, "{summary}");
    let resting = u64::from(CYCLE_RESTING.with(Cell::get));
    assert_eq!(
        resting,
        transfers + restarts,
        "premise: each request finds a record of the tenure's mutations in a block that is not durable: {summary}"
    );
}

const PINNED: [&str; 3] = [
    "handoff: seed 1 cycles 3: every tenure after a planned exit held every acknowledged mutation; transfers 1; \
     restarts 2; fills 16; removals 17; checks 48; identity 6117993a38a92ec9",
    "handoff: seed 2 cycles 3: every tenure after a planned exit held every acknowledged mutation; transfers 3; \
     restarts 0; fills 17; removals 16; checks 48; identity 7f3fa65d57143620",
    "handoff: 2 seeds of 3 planned exits; transfers 4; restarts 2; fills 33; removals 33; checks 96",
];

/// Control for the cycles' serve comparison. Before cycle 2 of seed 2 the earlier tenures have invalidated the warm
/// objects 1 and 3, filled object 1 again and filled object 8. The plant puts one object of the expectation back to
/// the warm volume's, and the cycle function returns that seed and cycle with the comparison's mismatch for the
/// object, in its three forms: the refill of object 1 served against its warm bytes held, object 3 missing against
/// its warm bytes held, and the fill of object 8 served against none held.
#[test]
fn control_a_flipped_expectation_fails_the_cycles_serve_comparison_with_its_seed_and_cycle() {
    let cases = [
        (
            1,
            "seed 2 cycle 2: object 1: served Some([1, 0, 0, 0, 165, ",
            "held Some([1, 0, 0, 0, 1, ",
        ),
        (
            3,
            "seed 2 cycle 2: object 3: served None, ",
            "held Some([3, 0, 0, 0, 3, ",
        ),
        (
            8,
            "seed 2 cycle 2: object 8: served Some([8, 0, 0, 0, 165, ",
            "held None",
        ),
    ];
    for (object, opens, holds) in cases {
        let planted = with_cell(&FLIP_AT, Some((2, 2, object)), || {
            crate::host::serve::tests::inline(|| handoff_cycles(1..=2, 3))
        });
        let Err(failure) = planted else {
            panic!("object {object}: the cycles passed under the flipped expectation");
        };
        assert!(
            failure.starts_with(opens) && failure.contains(holds),
            "object {object}: {failure}"
        );
    }
}

/// Control for the cycles' cut check: under the driver's switch that reopens admission at the machine's withdrawal
/// step, the cycle function returns its first transfer, cycle 0 of seed 1, with the cut check's mismatch: the settled
/// durable end the cycle reads on the turn the transfer exits lies past the end the record certifies.
#[test]
fn control_a_mutation_after_the_seal_fails_the_cycles_cut_check_at_the_first_transfer() {
    let failure = with_plant(Plant::MutationsAfterSeal, || {
        crate::host::serve::tests::inline(|| handoff_cycles(1..=2, 3))
    })
    .expect_err("a mutation after the seal moved the durable end past the certified one");
    assert_eq!(
        failure,
        "seed 1 cycle 0: the roll withdrew at durable end 34 over a record certifying 29"
    );
}

/// Control for the cycles' cut check at a requested restart. Seed 4 of the cycle function draws a requested restart
/// as its first exit. Under the machine's switch that withdraws where it would certify, the tenure ends as a restart
/// does and the cycle function returns cycle 0 of that seed with the cut check's mismatch: the settled durable end
/// the cycle reads on the turn the restart withdraws lies past the end the record certifies. That text names no exit
/// kind, so the control also reads what the failed tenure started: one machine, for a requested restart. Without the
/// switch the same call passes. With no switch and the record rewritten at that tenure's withdrawal boundary to
/// certify one LSN more, the same call returns the mismatch in the other direction: the record certifies past the
/// durable end.
#[test]
fn control_a_withdrawal_before_the_certify_fails_the_cycles_cut_check_at_a_requested_restart() {
    use crate::failover::planned::ExitKind;
    use crate::failover::planned::machine::tests::{Plant as Machine, with_plant as with_machine};
    let cycles = || crate::host::serve::tests::inline(|| handoff_cycles(4..=4, 1));
    cycles().unwrap_or_else(|failure| panic!("{failure}"));
    let failure = with_machine(Machine::TransferBeforeCertify, cycles)
        .expect_err("a withdrawal before the certify left the durable end past the certified one");
    assert_eq!(super::roll_tests::started_kind(), Some(ExitKind::Restart));
    assert_eq!(super::roll_tests::starts(), 1);
    assert_eq!(
        failure,
        "seed 4 cycle 0: the roll withdrew at durable end 29 over a record certifying 28"
    );
    let failure = with_cell(&CERTIFY_PAST, Some((4, 0)), cycles)
        .expect_err("the planted record certifies past the durable end");
    assert_eq!(super::roll_tests::started_kind(), Some(ExitKind::Restart));
    assert_eq!(super::roll_tests::starts(), 1);
    assert_eq!(
        failure,
        "seed 4 cycle 0: the roll withdrew at durable end 29 over a record certifying 30"
    );
}

/// A crash of the owner at each step boundary of its transfer. After fills stop and after the Publish, the record
/// still names the owner at its tenure with its standby named, and the owner's own restart serves every warm object
/// at `E + 1`. After the withdrawal, with the transfer written and its reply not yet adopted, the record names the
/// standby, whose restart serves every warm object.
#[test]
fn a_crash_at_each_step_of_the_transfer_leaves_one_restart_serving_the_cut() {
    use super::step_tests::{Choices, Reached, cycle, warm_objects};
    use crate::failover::planned::State;
    let before = record_of(&warm().0);
    CRASH_AT.with(|cell| cell.set(Some(State::Withdrawn)));
    let left = requested(
        (warm(), transfer_request, at_open),
        Answer::Commit,
        super::roll_tests::deadline(),
        |_| {},
    );
    CRASH_AT.with(|cell| cell.set(None));
    assert_eq!(left.exit, Exit::Rerun(crate::host::Rerun::Unwound));
    let c = crate::failover::takeover::tests::c_host();
    assert_eq!(
        (left.record.owner, left.record.attempts),
        (c, before.attempts + 2)
    );
    assert_eq!(
        (left.commands_after, left.medium_after, left.sends_after),
        (Some(0), Some(0), Some(0))
    );
    standby_serves(&left).unwrap_or_else(|failure| panic!("{failure}"));
    for state in [State::FillsStopped, State::Sealed] {
        CRASH_AT.with(|cell| cell.set(Some(state)));
        let left = requested(
            (warm(), transfer_request, at_open),
            Answer::Commit,
            super::roll_tests::deadline(),
            |_| {},
        );
        CRASH_AT.with(|cell| cell.set(None));
        assert_eq!(
            left.exit,
            Exit::Rerun(crate::host::Rerun::Unwound),
            "{state:?}"
        );
        assert_eq!(
            (left.record.owner, left.record.standby, left.record.attempts),
            (before.owner, before.standby, before.attempts + 1),
            "{state:?}: no transfer committed"
        );
        let mut held = warm_objects();
        let (mut choices, mut reached) = (Choices::of(5), Reached::default());
        let (volume, _, _) = crate::host::serve::tests::inline(|| {
            cycle(left.volume.clone(), &mut held, &mut choices, &mut reached)
        })
        .unwrap_or_else(|failure| panic!("{state:?}: {failure}"));
        assert_eq!(
            record_of(&volume.0).attempts,
            before.attempts + 2,
            "{state:?}"
        );
    }
}

/// The standby's own takeover compare-and-swap commits while the owner drains, before its transfer write: the
/// transfer fails its condition, the reread shows the standby's tenure, and the owner ends `Deposed` with no restart.
/// The standby, the one successor, then activates through its own restart's lineage arm and serves every warm object.
#[test]
fn a_takeover_that_races_the_transfer_leaves_one_successor() {
    let before = record_of(&warm().0);
    let left = requested(
        (warm(), transfer_request, at_open),
        Answer::TakenOver,
        super::roll_tests::deadline(),
        |_| {},
    );
    let c = crate::failover::takeover::tests::c_host();
    assert_eq!(left.exit, Exit::Deposed);
    assert_eq!(
        (left.record.owner, left.record.standby, left.record.attempts),
        (c, None, before.attempts + 2)
    );
    assert_eq!(
        (left.commands_after, left.medium_after, left.sends_after),
        (Some(0), Some(0), Some(0))
    );
    standby_serves(&left).unwrap_or_else(|failure| panic!("{failure}"));
}

#[test]
fn a_later_tenure_reads_overtaken_behind_a_refused_transfer_and_exited_behind_a_lost_reply() {
    use crate::failover::report::{ExitStatus, Restart};
    let rows = [
        (Answer::Commit, ExitStatus::Exited, Exit::Stopped),
        (
            Answer::Unknown { commit: true },
            ExitStatus::Exited,
            Exit::Deposed,
        ),
        (Answer::TakenOver, ExitStatus::Overtaken, Exit::Deposed),
        (Answer::TakenOverUnknown, ExitStatus::Exited, Exit::Deposed),
        (
            Answer::Moved,
            ExitStatus::Restarting(Restart::TransferRefused),
            Exit::Rerun(crate::host::Rerun::Planned),
        ),
    ];
    let c = crate::failover::takeover::tests::c_host();
    for (answer, status, exit) in rows {
        let left = requested(
            (warm(), transfer_request, at_open),
            answer,
            super::roll_tests::deadline(),
            |_| {},
        );
        assert_eq!(
            (left.status, &left.exit),
            (Some(status), &exit),
            "{answer:?}"
        );
        let moved = exit != Exit::Rerun(crate::host::Rerun::Planned);
        assert_eq!(left.record.owner == c, moved, "{answer:?}");
    }
}

#[test]
fn a_later_tenure_in_a_view_sent_ahead_of_the_transfer_reads_overtaken_with_no_answer_adopted() {
    use crate::failover::report::ExitStatus;
    use crate::failover::takeover::tests::{c_host, rewrite, taken};
    let volume = warm();
    let (store, before) = (volume.0.clone(), record_of(&volume.0));
    let taken_at = Cell::new(None);
    let left = requested_with(
        (volume, transfer_request, at_open),
        Answer::Commit,
        Built::BOTH,
        super::roll_tests::deadline(),
        |_| {},
        |slot| {
            let duties = slot.as_mut().unwrap();
            if duties.roll_certifying() && taken_at.get().is_none() {
                assert!(
                    matches!(duties.possible, super::Set::Away(None)),
                    "a certify leaves a pass nothing to stage over"
                );
                rewrite(&store, |record| taken(&record, record.standby.unwrap()));
                taken_at.set(Some(duties.views));
                duties.view_at = 0;
            }
        },
    );
    assert!(taken_at.get().is_some(), "the certify ran");
    assert!(left.transfer_entry.is_some(), "the transfer was submitted");
    assert_eq!(
        (left.status, &left.exit),
        (Some(ExitStatus::Overtaken), &Exit::Deposed)
    );
    assert_eq!(
        (left.record.owner, left.record.standby, left.record.attempts),
        (c_host(), None, before.attempts + 2)
    );
}

/// Ends C's latest attach entry in `store`'s volume record by one exact-version write, keeping its pair recorded.
fn end_c(store: &crate::storage::store::sim::Shared) {
    use crate::failover::records::{EventKind, Record, VolumeRecord};
    let key = crate::storage::store::Key::Volume(crate::failover::restart::tests::volume_id());
    let item = store.0.borrow().current(&key).cloned().unwrap();
    let mut record = VolumeRecord::decode(&item.value).unwrap();
    let c = crate::failover::takeover::tests::c_host();
    let at = record
        .events
        .iter()
        .rposition(|event| event.host == c)
        .unwrap();
    record.events[at].kind = EventKind::Ended;
    let write = crate::storage::store::Write::Exact {
        expect: item.version,
        value: record.encode(),
    };
    let mut store = store.clone();
    let _ = crate::storage::store::Store::write(&mut store, &key, &write);
}

/// Where a test ends the transfer target C's attach entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ended {
    /// Before the tenure starts, so every view of the drain shows C unenrolled.
    Before,
    /// After the seal, with a view due, so a view shows C unenrolled before the acknowledged certify withdraws.
    Sealed,
    /// At the withdrawal boundary, after the last view: only the transfer job's own enrollment read sees it.
    AtWithdrawal,
}

/// ENDED-GRANTS-NOTHING at each point it can be observed. A target whose entry a view shows ended keeps the tenure:
/// at the request's first view the request resumes `standby` before any drain stage, and after the seal the drain
/// resumes `standby` before the acknowledged certify withdraws, each with `E` and the owner unchanged. An end after
/// the last view reaches only the transfer job's enrollment read, which issues no write, so the owner ends in one
/// same-host restart with the exit restarting for a refused transfer and the record still naming it. Control: a job
/// that skips that read transfers the shard to C, whose ended entry gives it no tenure to activate.
#[test]
fn a_transfer_to_a_target_whose_entry_ended_writes_nothing_and_restarts_once() {
    use crate::failover::planned::State;
    use crate::failover::report::{ExitStatus, Restart, Resume};
    let before = record_of(&warm().0);
    for (ended, skipped) in [
        (Ended::Before, false),
        (Ended::Sealed, false),
        (Ended::AtWithdrawal, false),
        (Ended::AtWithdrawal, true),
    ] {
        let volume = warm();
        let store = volume.0.clone();
        if ended == Ended::Before {
            end_c(&store);
        }
        if ended == Ended::AtWithdrawal {
            let store = store.clone();
            AT_BOUNDARY.with(|cell| *cell.borrow_mut() = Some(Box::new(move || end_c(&store))));
        }
        ENROLLMENT_UNREAD.with(|cell| cell.set(skipped));
        let mut sealed = false;
        let left = requested_with(
            (volume, transfer_request, at_open),
            Answer::Commit,
            Built::BOTH,
            super::roll_tests::deadline(),
            |_| {},
            |slot| {
                let duties = slot.as_mut().unwrap();
                if ended == Ended::Sealed
                    && !sealed
                    && duties.planned_state() == Some(State::Sealed)
                {
                    end_c(&store);
                    duties.view_at = 0;
                    sealed = true;
                }
            },
        );
        ENROLLMENT_UNREAD.with(|cell| cell.set(false));
        AT_BOUNDARY.with(|cell| cell.borrow_mut().take());
        let label = format!("{ended:?}, skipped {skipped}");
        assert!(
            ended != Ended::Sealed || sealed,
            "{label}: the drain reached the seal"
        );
        if skipped {
            assert_eq!(
                left.record.owner,
                crate::failover::takeover::tests::c_host(),
                "{label}: the planted job transferred"
            );
            continue;
        }
        let unchanged = (before.owner, before.attempts + 1);
        assert_eq!(
            (left.record.owner, left.record.attempts),
            unchanged,
            "{label}: no transfer was written"
        );
        match ended {
            Ended::Before | Ended::Sealed => {
                assert_eq!(left.exit, Exit::Stopped, "{label}: the tenure kept serving");
                assert_eq!(
                    left.status,
                    Some(ExitStatus::Resumed(Resume::Standby)),
                    "{label}"
                );
                assert_eq!(left.drained, ended == Ended::Sealed, "{label}: drain stage");
                assert!(left.admission_open, "{label}: admission reopened");
            }
            Ended::AtWithdrawal => {
                assert_eq!(
                    left.exit,
                    Exit::Rerun(crate::host::Rerun::Planned),
                    "{label}"
                );
                assert_eq!(
                    left.status,
                    Some(ExitStatus::Restarting(Restart::TransferRefused)),
                    "{label}"
                );
            }
        }
    }
}

fn await_flip(store: &crate::storage::store::sim::Shared) {
    use crate::failover::loss::{Decision, Health, Phase, Receipt, decide};
    use crate::storage::store::{Key, Store, Write};
    let record = record_of(store);
    let lost = decide(&record, (record.active, Health::Lost), 0);
    let Decision::Provision(request) = lost else {
        panic!("{lost:?}");
    };
    let (spare, _) = record.spare.expect("the fixture's spare");
    let receipt = Receipt {
        request,
        layout: crate::failover::sim::layout(),
        attempt: 1,
        phase: Phase::Created(spare),
        held: false,
        released: false,
        fence: None,
        judged: None,
        cause: crate::failover::loss::Cause::Loss,
    };
    let write = Write::Create(crate::failover::records::Record::encode(&receipt));
    let written = Store::write(&mut store.clone(), &Key::Replacement(record.shard), &write);
    let committed = matches!(written, crate::storage::store::Outcome::Committed(_));
    assert!(committed, "{written:?}");
}

#[test]
fn a_transfer_beside_a_spare_that_awaits_its_flip_writes_nothing_and_restarts_once() {
    use crate::failover::planned::State;
    use crate::failover::report::{ExitStatus, Restart};
    let before = record_of(&warm().0);
    for at in [Ended::Before, Ended::Sealed, Ended::AtWithdrawal] {
        let volume = warm();
        let store = volume.0.clone();
        match at {
            Ended::Before => await_flip(&store),
            Ended::Sealed => {}
            Ended::AtWithdrawal => {
                let store = store.clone();
                let awaits: Box<dyn FnOnce()> = Box::new(move || await_flip(&store));
                AT_BOUNDARY.with(|cell| *cell.borrow_mut() = Some(awaits));
            }
        }
        let mut sealed = false;
        let left = requested_with(
            (volume, transfer_request, at_open),
            Answer::Commit,
            Built::BOTH,
            super::roll_tests::deadline(),
            |_| {},
            |slot| {
                let state = slot.as_mut().unwrap().planned_state();
                if at == Ended::Sealed && !sealed && state == Some(State::Sealed) {
                    await_flip(&store);
                    sealed = true;
                }
            },
        );
        AT_BOUNDARY.with(|cell| cell.borrow_mut().take());
        assert_eq!(sealed, at == Ended::Sealed, "{at:?}");
        let held = (left.record.owner, left.record.attempts);
        assert_eq!(held, (before.owner, before.attempts + 1), "{at:?}");
        assert_eq!(
            left.exit,
            Exit::Rerun(crate::host::Rerun::Planned),
            "{at:?}"
        );
        let refused = ExitStatus::Restarting(Restart::TransferRefused);
        assert_eq!(left.status, Some(refused), "{at:?}");
    }
}

/// A request whose capped deadline passes while it waits for its first view resumes `deadline` before any drain
/// stage: no machine starts, no drain stage stops a fill, and `E` stays. A second call of [`super::Duties::rolling`]
/// on the live duties keeps the tenure's ledger, so the same request delivered again binds `Repeat`, and a fresh
/// request with a higher sequence is accepted.
#[test]
fn an_expired_pending_request_resumes_before_any_drain_and_a_later_builder_call_keeps_the_ledger() {
    use crate::failover::report::{ExitStatus, Resume};
    let before = record_of(&warm().0);
    let mut phase = 0;
    let left = requested_with(
        (warm(), transfer_request, at_open),
        Answer::Commit,
        Built::BOTH,
        crate::failover::planned::Deadline::new(1).unwrap(),
        |_| {},
        |slot| {
            if phase == 0 && super::roll_tests::resumed_reason().is_some() {
                let duties = slot
                    .take()
                    .unwrap()
                    .rolling(super::roll_tests::deadline(), 0);
                *slot = Some(duties);
                let duties = slot.as_mut().unwrap();
                let record = *duties.read.as_ref().unwrap().value();
                duties.deliver(&transfer_request(&record));
                let target = record.standby.unwrap();
                duties.deliver(&sealed(&record, Kind::Transfer { target }, 2));
                phase = 1;
            }
        },
    );
    let bound = bindings();
    assert_eq!(
        bound,
        [Binding::Accept, Binding::Repeat, Binding::Accept],
        "the repeat kept its operation across the second builder call"
    );
    assert_eq!(super::roll_tests::starts(), 0, "no machine started");
    assert!(!left.drained, "no drain stage");
    assert_eq!(left.status, Some(ExitStatus::Resumed(Resume::Deadline)));
    assert_eq!(left.record.attempts, before.attempts + 1);
}

/// A change the test makes to the duties after the request's acceptance.
type Halt = fn(&mut TestDuties<'_>);

/// REQUEST-START over a capture that cannot publish: a transfer and a restart accepted while the capture refuses
/// every later start, or after the open stopped, resume `cut` at their first view with no drain stage and `E`
/// unchanged.
#[test]
fn a_request_whose_capture_cannot_publish_resumes_cut_before_any_drain() {
    use crate::failover::report::{ExitStatus, Resume};
    let before = record_of(&warm().0);
    let halts: [(Halt, &str); 2] = [
        (
            |duties| duties.capture.as_mut().unwrap().start_at = u64::MAX,
            "every capture start refused",
        ),
        (
            |duties| duties.open = super::Open::Stopped,
            "the open stopped",
        ),
    ];
    let requests: [(Request, &str); 2] =
        [(transfer_request, "transfer"), (restart_request, "restart")];
    for (request, kind) in requests {
        for (halt, how) in halts {
            let mut halted = false;
            let left = requested_with(
                (warm(), request, at_open),
                Answer::Commit,
                Built::BOTH,
                super::roll_tests::deadline(),
                |_| {},
                |slot| {
                    if !halted && last_bound() == Some(Binding::Accept) {
                        halt(slot.as_mut().unwrap());
                        halted = true;
                    }
                },
            );
            assert!(halted, "{kind}, {how}: the request was accepted");
            assert!(!left.drained, "{kind}, {how}: no drain stage");
            assert_eq!(
                left.status,
                Some(ExitStatus::Resumed(Resume::Cut)),
                "{kind}, {how}"
            );
            assert_eq!(
                left.record.attempts,
                before.attempts + 1,
                "{kind}, {how}: no E consumed"
            );
        }
    }
}

/// Whether the capture pass of `duties` is idle.
fn pass_idle<S: crate::storage::store::Store>(
    duties: &super::Duties<
        '_,
        S,
        crate::storage::store::sim::MemLog,
        crate::storage::test_platform::TestPlatform,
    >,
) -> bool {
    use super::capture::Pass;
    (duties.capture.as_ref()).is_some_and(|capture| matches!(capture.pass, Pass::Idle))
}

/// Makes a publication due on each turn until a capture pass walks, and from then lets [`over_a_pass`] deliver the
/// request, so the duties accept it over a pass under way.
fn walk_a_pass(duties: &mut TestDuties<'_>) {
    if PASS_WALKS.with(Cell::get) {
        return;
    }
    match pass_idle(duties) {
        true => {
            let capture = duties.capture.as_mut().unwrap();
            (capture.publish_due, capture.start_at) = (true, 0);
        }
        false => PASS_WALKS.with(|cell| cell.set(true)),
    }
}

fn over_a_pass(_: bool) -> bool {
    PASS_WALKS.with(Cell::get)
}

struct OverPass {
    left: Requested,
    /// Whether a capture pass was under way on the turn after the acceptance.
    busy_at_accept: Option<bool>,
    /// At the machine's start, `Some(false)` for an idle capture pass and `Some(true)` for a pass under way; `None`
    /// when no machine started.
    busy_at_start: Option<bool>,
    /// Counts planned capture starts the harness answered with `Published::NoSlot`.
    no_slot: u32,
}

/// A restart request the duties accept over an idle capture pass or, with `pass`, over a pass under way. When the
/// roll requests a start and the capture pass is idle, the harness returns `Published::NoSlot` to model a full
/// checkpoint set.
fn a_requested_restart_over_a_pass(pass: bool) -> OverPass {
    use crate::failover::planned::Published;
    let (mut busy_at_accept, mut no_slot) = (None, 0);
    let (mut busy_at_start, mut active) = (None, false);
    let deliver: Deliver = if pass { over_a_pass } else { at_open };
    let left = with_cell(&PASS_WALKS, false, || {
        requested_with(
            (warm(), restart_request, deliver),
            Answer::Commit,
            Built::BOTH,
            super::roll_tests::deadline(),
            |_| {},
            |slot| {
                let duties = slot.as_mut().unwrap();
                if pass {
                    walk_a_pass(duties);
                }
                let idle = pass_idle(duties);
                // The capture runs before the roll in a turn, so the pass reads here as it stood when the machine
                // started on the previous turn.
                if !active && duties.roll_active() {
                    busy_at_start = Some(!idle);
                }
                active = duties.roll_active();
                if busy_at_accept.is_none() && last_bound() == Some(Binding::Accept) {
                    busy_at_accept = Some(!idle);
                }
                if duties.roll_asks_start() && idle {
                    duties.planned_pass(None, Published::NoSlot);
                    no_slot += 1;
                }
            },
        )
    });
    OverPass {
        left,
        busy_at_accept,
        busy_at_start,
        no_slot,
    }
}

/// The restart waits for an idle pass and a read matching the view's checkpoint and cut.
#[test]
fn a_requested_restart_waits_for_the_pass_and_a_reconciled_read() {
    for pass in [false, true] {
        let over = a_requested_restart_over_a_pass(pass);
        let label = format!("a pass under way at the acceptance: {pass}");
        assert_eq!(over.busy_at_accept, Some(pass), "{label}");
        assert_eq!(
            (over.left.resumed, over.left.exit),
            (None, Exit::Rerun(crate::host::Rerun::Planned)),
            "{label}: the restart ended"
        );
        assert_eq!(
            over.busy_at_start,
            Some(false),
            "{label}: the machine started over a busy pass"
        );
        assert_eq!(
            over.no_slot > 0,
            !pass,
            "{label}: a planned start where no publication of the tenure stands"
        );
        assert!(over.left.drained, "{label}: the restart drained");
        assert_eq!(
            over.left.started,
            Some(crate::failover::planned::ExitKind::Restart),
            "{label}"
        );
    }
}

/// A restart request on duties whose publication is due again on every turn from the acceptance until the machine
/// starts, as under writes that pass the capture's byte trigger during each pass; with `pass`, the duties accept
/// the request over a pass under way. Returns the requested tenure and the passes that published from the
/// acceptance to the machine's start.
fn a_requested_restart_under_due_publications(pass: bool) -> (Requested, u64) {
    let (mut accepted, mut started) = (false, false);
    let (mut from, mut passes) = (None, 0);
    let deliver: Deliver = if pass { over_a_pass } else { at_open };
    let left = with_cell(&PASS_WALKS, false, || {
        with_cell(&STOP_AT, Some(600), || {
            requested_with(
                (warm(), restart_request, deliver),
                Answer::Commit,
                Built::BOTH,
                super::roll_tests::deadline(),
                |_| {},
                |slot| {
                    let duties = slot.as_mut().unwrap();
                    if pass {
                        walk_a_pass(duties);
                    }
                    accepted |= last_bound() == Some(Binding::Accept);
                    started |= duties.roll_active();
                    if !accepted || started {
                        return;
                    }
                    let capture = duties.capture.as_mut().unwrap();
                    passes = capture.published - *from.get_or_insert(capture.published);
                    (capture.publish_due, capture.start_at) = (true, 0);
                },
            )
        })
    });
    assert!(accepted, "the request was accepted");
    (left, passes)
}

/// An accepted restart holds the capture's elective starts until its machine starts: with a publication due on
/// every turn, no pass starts after the acceptance, a pass under way at the acceptance publishes, and the restart
/// starts its machine and ends `Rerun(Planned)`.
#[test]
fn an_accepted_restart_holds_elective_capture_starts() {
    for pass in [false, true] {
        let (left, passes) = a_requested_restart_under_due_publications(pass);
        let label = format!("a pass under way at the acceptance: {pass}");
        assert_eq!(
            passes,
            u64::from(pass),
            "{label}: the passes that published before the machine started"
        );
        assert_eq!(
            left.started,
            Some(crate::failover::planned::ExitKind::Restart),
            "{label}"
        );
        assert_eq!(
            (left.resumed, left.exit),
            (None, Exit::Rerun(crate::host::Rerun::Planned)),
            "{label}"
        );
    }
}

/// A start condition a requested restart meets at its first view after the acceptance. The duties accept each
/// request over a capture pass under way, except under `Opening`, where the pass is idle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AtStart {
    /// The view names a later tenure of the same owner.
    LaterTenure,
    /// Every capture start after the acceptance is refused.
    CaptureHalted,
    /// The duties hold no read at the start of each of the first 40 turns after the acceptance, as after a store
    /// refusal.
    NoRead,
    /// The open stands at `Opening` with its read held and its next Open not yet due on each of the first 40 turns
    /// after the acceptance, as after an Open that returned its read with the log still closed. The pass is idle, so
    /// the first view after the acceptance meets every other start condition.
    Opening,
}

/// What a restart request met under `case`: the requested tenure, whether a capture pass was under way on the turn
/// it resumed, and whether its machine started early: on a turn that began with no read and adopted no view, or on
/// a turn that ran with the open at `Opening`.
fn a_requested_restart_at(case: AtStart) -> (Requested, Option<bool>, bool) {
    let (mut accepted, mut held) = (false, 0_u32);
    let (mut busy_at_resume, mut early) = (None, false);
    let (mut last_seen, mut active, mut cleared) = (None, false, false);
    let mut opening = false;
    let pass = case != AtStart::Opening;
    let deliver: Deliver = if pass { over_a_pass } else { at_open };
    let left = with_cell(&PASS_WALKS, false, || {
        with_cell(&STOP_AT, Some(600), || {
            requested_with(
                (warm(), restart_request, deliver),
                Answer::Commit,
                Built::BOTH,
                super::roll_tests::deadline(),
                |_| {},
                |slot| {
                    let duties = slot.as_mut().unwrap();
                    if pass {
                        walk_a_pass(duties);
                    }
                    if busy_at_resume.is_none() && super::roll_tests::resumed_reason().is_some() {
                        busy_at_resume = Some(!pass_idle(duties));
                    }
                    let seen =
                        (duties.rolling.as_ref()).and_then(|roll| roll.seen.map(|(_, view)| view));
                    let started = duties.roll_active() && !active;
                    // A machine that starts on a turn that began with no read and adopted no view started unread.
                    early |= cleared && seen == last_seen && started;
                    early |= opening && started;
                    (last_seen, active, cleared) = (seen, duties.roll_active(), false);
                    // The last turn ran at `Opening` and left the open there; an open it stopped stays stopped.
                    if std::mem::take(&mut opening) && duties.open == super::Open::Opening {
                        (duties.open, duties.open_at) = (super::Open::Opened, 0);
                    }
                    if !accepted && last_bound() == Some(Binding::Accept) {
                        accepted = true;
                        match case {
                            AtStart::LaterTenure => {}
                            AtStart::CaptureHalted => {
                                duties.capture.as_mut().unwrap().start_at = u64::MAX;
                            }
                            AtStart::NoRead | AtStart::Opening => held = 40,
                        }
                    }
                    if !accepted || duties.roll_active() {
                        return;
                    }
                    if held > 0 {
                        match case {
                            // A next Open due at `u64::MAX` submits no Open, so the turn keeps the read.
                            AtStart::Opening if duties.open == super::Open::Opened => {
                                (duties.open, duties.open_at) = (super::Open::Opening, u64::MAX);
                                opening = true;
                            }
                            AtStart::Opening => {}
                            _ => (duties.read, cleared) = (None, true),
                        }
                        held -= 1;
                    }
                    let roll = duties.rolling.as_mut().unwrap();
                    if case == AtStart::LaterTenure
                        && let Some((record, _)) = roll.seen.as_mut()
                    {
                        record.attempts += 1;
                    }
                },
            )
        })
    });
    assert!(accepted, "{case:?}: the request was accepted");
    (left, busy_at_resume, early)
}

/// The restart's wait for an idle pass and a reconciled read follows the machine's record check and the capture
/// check: a view that names a later tenure resumes `store`, and a capture that refuses every later start resumes
/// `cut`, each while the pass still walks, with no drain stage and `E` unchanged. Duties
/// with no read keep the request accepted with fills open until a view restores the read, and duties whose open
/// stands at `Opening` keep it so until the open reaches `Opened`; the restart then withdraws and ends
/// `Rerun(Planned)`.
#[test]
fn a_requested_restart_resumes_or_waits_by_its_first_view() {
    use crate::failover::report::{ExitStatus, Resume};
    let before = record_of(&warm().0);
    for (case, reason) in [
        (AtStart::LaterTenure, Resume::Store),
        (AtStart::CaptureHalted, Resume::Cut),
    ] {
        let (left, busy_at_resume, _) = a_requested_restart_at(case);
        assert_eq!(left.status, Some(ExitStatus::Resumed(reason)), "{case:?}");
        assert!(!left.drained, "{case:?}: no drain stage");
        assert_eq!(
            left.record.attempts,
            before.attempts + 1,
            "{case:?}: no E consumed"
        );
        assert_eq!(
            busy_at_resume,
            Some(true),
            "{case:?}: the pass still walked"
        );
    }
    for (case, early_start) in [
        (AtStart::NoRead, "the duties held no read"),
        (AtStart::Opening, "the open stood at Opening"),
    ] {
        let (left, _, early) = a_requested_restart_at(case);
        assert!(!early, "the machine started while {early_start}");
        assert_eq!(left.resumed, None, "{case:?}");
        assert_eq!(
            left.exit,
            Exit::Rerun(crate::host::Rerun::Planned),
            "{case:?}"
        );
    }
}

/// Duties built through `requesting` alone start no roll at the tenure's bound, in either builder order the roll
/// starts once `rolling` was called, and its cap stays its own: the request cap of 1 µs leaves the roll running to
/// its restart.
#[test]
fn only_duties_built_through_rolling_roll_at_the_bound() {
    let alone = with_cell(&STOP_AT, Some(600), || {
        requested_with(
            (warm(), transfer_request, |_| false),
            Answer::Commit,
            Built {
                capturing: true,
                rolling: false,
            },
            crate::failover::planned::Deadline::new(1).unwrap(),
            |slot| slot.as_mut().unwrap().roll_due = true,
            |_| {},
        )
    });
    assert_eq!(alone.started, None, "requesting alone rolls nothing");
    assert_eq!(alone.exit, Exit::Stopped);
    let after = requested_with(
        (warm(), transfer_request, |_| false),
        Answer::Commit,
        Built {
            capturing: true,
            rolling: false,
        },
        crate::failover::planned::Deadline::new(1).unwrap(),
        |slot| {
            let duties = slot
                .take()
                .unwrap()
                .rolling(super::roll_tests::deadline(), 0);
            *slot = Some(duties);
            slot.as_mut().unwrap().roll_due = true;
        },
        |_| {},
    );
    assert!(matches!(
        after.started,
        Some(crate::failover::planned::ExitKind::Roll { .. })
    ));
    assert_eq!(after.exit, Exit::Rerun(crate::host::Rerun::Planned));
    // The other builder order: `rolling` first, then `requesting` with the 1 µs cap. A roll under the request cap
    // would resume `deadline` on its first clock reading.
    let before = requested_with(
        (warm(), transfer_request, |_| false),
        Answer::Commit,
        Built::BOTH,
        crate::failover::planned::Deadline::new(1).unwrap(),
        |slot| slot.as_mut().unwrap().roll_due = true,
        |_| {},
    );
    assert!(matches!(
        before.started,
        Some(crate::failover::planned::ExitKind::Roll { .. })
    ));
    assert_eq!(before.resumed, None, "the roll kept its own cap");
    assert_eq!(before.exit, Exit::Rerun(crate::host::Rerun::Planned));
}

/// A request on duties with no capture policy resumes `cut` at its start: no drain stage, no `E`, and its exit reads
/// resumed, for a transfer and for a restart alike.
#[test]
fn a_request_with_no_capture_policy_resumes_cut_before_any_drain() {
    use crate::failover::report::{ExitStatus, Resume};
    let before = record_of(&warm().0);
    for request in [transfer_request as Request, restart_request] {
        let left = requested_with(
            (warm(), request, at_open),
            Answer::Commit,
            Built {
                capturing: false,
                rolling: false,
            },
            super::roll_tests::deadline(),
            |_| {},
            |_| {},
        );
        assert_eq!(left.resumed, Some(Resume::Cut));
        assert_eq!(left.status, Some(ExitStatus::Resumed(Resume::Cut)));
        assert!(!left.drained, "no drain stage");
        assert_eq!(left.record.attempts, before.attempts + 1);
        assert_eq!(left.exit, Exit::Stopped);
    }
}

#[test]
fn a_second_copy_of_an_accepted_restart_under_a_new_sequence_binds_repeat_and_one_exit_runs() {
    let before = record_of(&warm().0);
    let mut copies = 0;
    let left = requested_with(
        (warm(), restart_request, at_open),
        Answer::Commit,
        Built::BOTH,
        super::roll_tests::deadline(),
        |_| {},
        |slot| {
            let duties = slot.as_mut().unwrap();
            if copies == 0 && duties.planned_state().is_some() {
                let record = *duties.read.as_ref().unwrap().value();
                let deadline = NonZeroU32::new(u32::MAX).unwrap();
                duties.deliver(&copied(&record, Kind::Restart, (1, 2), deadline));
                copies += 1;
            }
        },
    );
    assert_eq!(copies, 1);
    assert_eq!(bindings(), [Binding::Accept, Binding::Repeat]);
    assert_eq!(super::roll_tests::starts(), 1);
    assert_eq!(left.exit, Exit::Rerun(crate::host::Rerun::Planned));
    assert_eq!(left.record.attempts, before.attempts + 1);
}

/// The accepted request delivered again while its own drain runs binds `Repeat`: one machine starts, one transfer
/// commits, and the incarnation ends `Stopped`. An authentic request followed in the same delivery by bytes that
/// fail the tag still reaches the ledger.
#[test]
fn a_repeat_during_the_drain_starts_nothing_and_a_bad_tag_beside_it_hides_nothing() {
    use crate::failover::planned::State;
    let before = record_of(&warm().0);
    let mut repeated = false;
    let left = requested_with(
        (warm(), transfer_request, at_open),
        Answer::Commit,
        Built::BOTH,
        super::roll_tests::deadline(),
        |_| {},
        |slot| {
            let duties = slot.as_mut().unwrap();
            if !repeated && duties.planned_state() == Some(State::FillsStopped) {
                let record = *duties.read.as_ref().unwrap().value();
                duties.deliver(&transfer_request(&record));
                repeated = true;
            }
        },
    );
    assert_eq!(bindings(), [Binding::Accept, Binding::Repeat]);
    assert_eq!(super::roll_tests::starts(), 1);
    assert_eq!(left.exit, Exit::Stopped);
    assert_eq!(left.record.attempts, before.attempts + 2);

    let mut delivered = false;
    let left = requested_with(
        (warm(), |_| Vec::new(), |_| false),
        Answer::Commit,
        Built::BOTH,
        super::roll_tests::deadline(),
        |_| {},
        |slot| {
            let duties = slot.as_mut().unwrap();
            if !delivered
                && duties.open() == super::Open::Opened
                && let Some(read) = duties.read.as_ref()
            {
                let valid = transfer_request(read.value());
                let mut forged = valid.clone();
                *forged.last_mut().unwrap() ^= 1;
                duties.deliver(&valid);
                duties.deliver(&forged);
                delivered = true;
            }
        },
    );
    assert_eq!(
        bindings(),
        [Binding::Accept],
        "the forged bytes bind nothing"
    );
    assert_eq!(left.exit, Exit::Stopped);
    assert_eq!(
        left.record.owner,
        crate::failover::takeover::tests::c_host()
    );
}

/// The published entry reads `roll_active` for a same-host restart alone: a transfer's drain and its outstanding
/// write read it clear, and a requested restart reads it set.
#[test]
fn roll_active_reads_a_same_host_restart_and_a_transfer_reads_clear() {
    let transfer = holding(HELD_TURNS, || {
        requested(
            (warm(), transfer_request, at_open),
            Answer::Commit,
            super::roll_tests::deadline(),
            |_| {},
        )
    });
    assert_eq!(
        transfer.rolling_entry.map(|entry| entry.1),
        Some(Some(false))
    );
    assert_eq!(
        transfer.transfer_entry.map(|entry| entry.1),
        Some(Some(false))
    );
    let restart = requested(
        (warm(), restart_request, at_open),
        Answer::Commit,
        super::roll_tests::deadline(),
        |_| {},
    );
    assert_eq!(restart.rolling_entry.map(|entry| entry.1), Some(Some(true)));
}

/// Equal clock readings: with the duties' clock frozen from the seal on and a view due on every turn, a view
/// submitted before the transfer's lost-reply outcome reads the record from before the write. The machine waits for
/// a view submitted after that outcome, which shows the committed transfer, and the owner ends `Deposed` with its
/// exit `exited`.
#[test]
fn a_view_submitted_before_the_outcome_decides_nothing_whatever_the_clock_reads() {
    use crate::failover::planned::State;
    use crate::failover::report::ExitStatus;
    let left = with_cell(&FREEZE_AT, Some(State::Sealed), || {
        requested_with(
            (warm(), transfer_request, at_open),
            Answer::Unknown { commit: true },
            Built::BOTH,
            super::roll_tests::deadline(),
            |_| {},
            |slot| {
                let duties = slot.as_mut().unwrap();
                if duties.planned_state().is_some() || duties.views > 0 {
                    duties.view_at = 0;
                }
            },
        )
    });
    assert_eq!(left.exit, Exit::Deposed);
    assert_eq!(left.status, Some(ExitStatus::Exited));
    assert_eq!(
        left.record.owner,
        crate::failover::takeover::tests::c_host()
    );
}

/// The transfer conditions on the version the acknowledged certify committed. Volume reads fail from the seal to
/// the certify, so the certify waits for a view that read the volume record; meanwhile a same-content rewrite moves
/// the record to the next version and that view adopts it. The transfer's version condition then fails, and the
/// tenure ends in its one same-host restart with the exit restarting for a refused transfer.
#[test]
fn the_transfer_conditions_on_the_certified_version_whatever_later_views_read() {
    use crate::failover::report::{ExitStatus, Restart};
    let before = record_of(&warm().0);
    let left = with_cell(&GATED, true, || {
        requested_with(
            (warm(), transfer_request, at_open),
            Answer::Commit,
            Built::BOTH,
            super::roll_tests::deadline(),
            |_| {},
            |slot| {
                let duties = slot.as_mut().unwrap();
                if duties.planned_state().is_some() {
                    duties.view_at = 0;
                }
            },
        )
    });
    VOLUME_GATE.with(|cell| cell.set(0));
    assert_eq!(left.exit, Exit::Rerun(crate::host::Rerun::Planned));
    assert_eq!(
        left.status,
        Some(ExitStatus::Restarting(Restart::TransferRefused))
    );
    assert_eq!(
        (left.record.owner, left.record.attempts),
        (before.owner, before.attempts + 1)
    );
}

/// A transfer request whose own deadline, 3 ms from receipt, falls after the harness's withdrawal and before the
/// held transfer's outcome.
fn transfer_by_3_ms(record: &ShardRecord) -> Vec<u8> {
    let target = record.standby.unwrap();
    sealed_by(
        record,
        Kind::Transfer { target },
        1,
        NonZeroU32::new(3_000).unwrap(),
    )
}

/// A request deadline that passes after the withdrawal and before the transfer's outcome restarts nothing: the
/// driver's outcome decides the exit. An acknowledged transfer and a lost reply whose write committed read `exited`,
/// a lost reply whose write did not commit reads restarting for an unknown transfer, and a refused one restarting
/// for a refused transfer.
#[test]
fn a_request_deadline_after_the_withdrawal_leaves_the_exit_to_the_transfer_outcome() {
    use crate::failover::report::{ExitStatus, Restart};
    let rows = [
        (Answer::Commit, ExitStatus::Exited),
        (Answer::Unknown { commit: true }, ExitStatus::Exited),
        (
            Answer::Unknown { commit: false },
            ExitStatus::Restarting(Restart::TransferUnknown),
        ),
        (
            Answer::Moved,
            ExitStatus::Restarting(Restart::TransferRefused),
        ),
    ];
    for (answer, status) in rows {
        let left = holding(HELD_TURNS, || {
            requested(
                (warm(), transfer_by_3_ms, at_open),
                answer,
                super::roll_tests::deadline(),
                |_| {},
            )
        });
        assert!(
            left.commands_after.is_some(),
            "{answer:?}: the owner withdrew"
        );
        assert_eq!(left.status, Some(status), "{answer:?}");
    }
}

/// A transfer the store refuses with `Denied`, a documented noncommit, ends in one same-host restart with the exit
/// restarting for a refused transfer. A transfer whose commit the client then reads as a regression, a client alarm
/// after the store committed, ends the incarnation `Rerun(Withdrawn)` with no emission after the withdrawal; the
/// record names the standby owner, and the standby's restart serves the cut.
#[test]
fn a_denied_transfer_restarts_once_and_an_alarm_after_its_commit_ends_withdrawn() {
    use crate::failover::report::{ExitStatus, Restart};
    let before = record_of(&warm().0);
    let denied = requested(
        (warm(), transfer_request, at_open),
        Answer::Denied,
        super::roll_tests::deadline(),
        |_| {},
    );
    assert_eq!(denied.exit, Exit::Rerun(crate::host::Rerun::Planned));
    assert_eq!(
        denied.status,
        Some(ExitStatus::Restarting(Restart::TransferRefused))
    );
    assert_eq!(
        (denied.record.owner, denied.record.attempts),
        (before.owner, before.attempts + 1)
    );
    let alarmed = requested(
        (warm(), transfer_request, at_open),
        Answer::Skewed,
        super::roll_tests::deadline(),
        |_| {},
    );
    assert_eq!(alarmed.exit, Exit::Rerun(crate::host::Rerun::Withdrawn));
    assert_eq!(
        (
            alarmed.commands_after,
            alarmed.medium_after,
            alarmed.sends_after
        ),
        (Some(0), Some(0), Some(0))
    );
    assert_eq!(
        (alarmed.record.owner, alarmed.record.attempts),
        (
            crate::failover::takeover::tests::c_host(),
            before.attempts + 2
        )
    );
    standby_serves(&alarmed).unwrap_or_else(|failure| panic!("{failure}"));
}

/// A view whose shard read fails beside a volume read that succeeds shows nothing of the target's enrollment. Volume
/// reads fail from the seal until the certify is acknowledged, which holds that certify back; from then to the
/// withdrawal every shard read fails and volume reads succeed. The held certify then withdraws the tenure and the
/// transfer commits, naming the standby owner, with no resume.
#[test]
fn a_failed_shard_read_beside_a_read_volume_record_keeps_the_certified_transfer() {
    let before = record_of(&warm().0);
    super::roll_tests::reset();
    AT_BOUNDARY.with(|cell| {
        *cell.borrow_mut() = Some(Box::new(|| SHARD_DOWN.with(|down| down.set(false))));
    });
    let mut phase = 0;
    let left = requested_with(
        (warm(), transfer_request, at_open),
        Answer::Commit,
        Built::BOTH,
        super::roll_tests::deadline(),
        |_| {},
        |slot| {
            let duties = slot.as_mut().unwrap();
            // Each phase asks for one view at once.
            if phase == 0 && duties.roll_sealed() {
                VOLUME_DOWN.with(|down| down.set(true));
                (phase, duties.view_at) = (1, 0);
            }
            if phase == 1 && duties.roll_certify_held() {
                VOLUME_DOWN.with(|down| down.set(false));
                SHARD_DOWN.with(|down| down.set(true));
                (phase, duties.view_at) = (2, 0);
            }
        },
    );
    SHARD_DOWN.with(|down| down.set(false));
    VOLUME_DOWN.with(|down| down.set(false));
    AT_BOUNDARY.with(|cell| cell.borrow_mut().take());
    assert_eq!(
        phase, 2,
        "the certify was held behind the unread volume record"
    );
    assert_eq!(super::roll_tests::resumed_reason(), None);
    assert_eq!(left.exit, Exit::Stopped);
    assert_eq!(
        (left.record.owner, left.record.attempts),
        (before.standby.unwrap(), before.attempts + 2)
    );
}

/// When the link toward the client admits sends again in a transfer beside a queued PUT RESULT.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Opens {
    /// After the result waited this many turns of the transfer; a transfer that waits in its stage 1 holds that stage
    /// for all of them.
    InStageOne(u32),
    /// On the turn after the transfer resumed.
    AfterTheResume,
}

/// The deadline of a transfer's stage 1 beside a queued result.
const STAGE_ONE_CAP_US: u64 = 400 * crate::host::serve::loop_tests::ROUND_US;

/// The planned exit a case beside a queued PUT RESULT requests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
    Transfer,
    Restart,
}

/// The first turn after the request on which the authority left `Serving`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Left {
    /// The turn's clock reading.
    at: u64,
    /// Whether a published fill's first PUT RESULT waited before that turn's duties ran.
    owed: bool,
    cause: Option<crate::failover::serving::Cause>,
}

/// What a case beside a queued PUT RESULT showed.
struct Beside {
    /// Each check that failed.
    failures: Vec<String>,
    /// The request's capped deadline, from its receipt.
    due: Option<u64>,
    left: Option<Left>,
    exit: Exit,
}

/// A planned exit beside a published wire fill whose first PUT RESULT waits behind blocked sends: the client uploads
/// an empty object, sends toward it block once it holds the owner's READY, the fill publishes, and the owner then
/// receives the request `asked` names under a cap of `cap_us`. With `refused` set, the planned capture's Publish is
/// refused (a planted stale epoch). While the planned exit runs and the result waits, the tenure holds an interval
/// INVALIDATE every other turn. The link opens as `opens` says. A transfer whose link opens in stage 1 runs with its
/// completion held for [`HELD_TURNS`] turns, over which the client keeps asking the withdrawn owner for warm objects.
///
/// Checks RESULT-BEFORE-WITHDRAWAL for the exit: the drain holds stage 1 while the result waits and leaves it only
/// after a send took the result; no INVALIDATE is refused `Closed` before the result leaves or the tenure resumes;
/// after a transfer's withdrawal the old owner sends nothing while GETs toward it are delivered or in flight; and an
/// exit whose link stays blocked to the deadline resumes in place, on the first turn at or past the deadline, with
/// `E`, the sessions sampled after the resuming turn, the authority, and the record's owner and standby unchanged,
/// after which the result is sent. A refused Publish resumes the exit `cut` before the deadline, with the result
/// still queued. The client's upload ends `Published`; a transfer that completes names the standby owner at `E + 2`
/// and ends `Stopped`, and a restart ends `Rerun::Planned` with the owner and standby unchanged.
fn exit_beside_a_queued_result(asked: Asked, opens: Opens, cap_us: u64, refused: bool) -> Beside {
    let withdraws = asked == Asked::Transfer && matches!(opens, Opens::InStageOne(_));
    match withdraws {
        true => holding(HELD_TURNS, || {
            beside_a_queued_result(asked, opens, cap_us, refused)
        }),
        false => beside_a_queued_result(asked, opens, cap_us, refused),
    }
}

fn beside_a_queued_result(asked: Asked, opens: Opens, cap_us: u64, refused: bool) -> Beside {
    use super::capture::STALE_EPOCH;
    use super::cover_tests::{entry, key_on, pages};
    use super::step_tests::{NEVER, STEP_US, step_duties_on};
    use crate::failover::planned::{Deadline, ExitKind};
    use crate::failover::report::Resume;
    use crate::failover::serving::State;
    use crate::net::link::Faults;
    use crate::net::{DrainStage, PeerId, SessionState, UploadOutcome};
    use crate::storage::{CacheVersion, InvalidateError, WorkBudget};
    use std::cell::RefCell;
    use std::sync::atomic::Ordering;

    const FILLED: u8 = 200;
    let round = crate::host::serve::loop_tests::ROUND_US;
    super::roll_tests::reset();
    let failures = RefCell::new(Vec::<String>::new());
    let fail = |failure: String| failures.borrow_mut().push(failure);
    let upload = Cell::new(None);
    let (prepared, open, outcome) = (Cell::new(false), Cell::new(false), Cell::new(None));
    let (resumed, done_at) = (Cell::new(false), Cell::new(None::<u64>));
    let (carried_at, offered) = (Cell::new(None::<u64>), Cell::new(0_usize));
    let own = OWN_PUBLICATION.with(Cell::get);
    let (stands, passes) = (Cell::new(!own), Cell::new(None::<(u64, u64)>));
    let blocked = Faults {
        would_block: 100,
        ..Faults::default()
    };
    let before = record_of(&warm().0);
    let (mut due, mut left) = (None::<u64>, None::<Left>);
    let (exit, record) = crate::host::serve::loop_tests::staged_over_on(
        warm(),
        own_alone(),
        || crate::storage::warm_sim::storage(1),
        |mut stage| {
            let policy = Some(super::capture_tests::policy_every(NEVER));
            let mut duties = step_duties_on(&stage, stage.store.clone(), policy, STEP_US)
                .requesting(key(), Deadline::new(cap_us).unwrap());
            let storage = stage.storage;
            let shared = stage.store.clone();
            let (mut requested, mut held, mut stage_left) = (None::<u64>, 0_u32, false);
            let (mut epochs_before, mut withdrawn_sent) = (None, None::<u64>);
            let (mut invalidations, mut admitted, mut waited) = (0_usize, 0_usize, 0_u32);
            let mut held_turns = 0_u32;
            // The driver's withdrawal boundary marks the turn from whose end on the old owner sends nothing.
            let boundary = Rc::new(Cell::new(false));
            let marked = boundary.clone();
            BOUNDARY.with(|cell| {
                *cell.borrow_mut() = Some(Box::new(move || marked.set(true)));
            });
            let (served, _) = stage.serve_until(
                |rounds, turn, stop| {
                    let now = turn * round;
                    let mut client = rounds.client.borrow_mut();
                    let active = client.state() == SessionState::Active && stands.get();
                    if upload.get().is_none() && active {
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
                    drop(client);
                    // From the withdrawal boundary on the client keeps asking the old owner for warm objects; a
                    // closed owner receives nothing, so a datagram toward it stays in flight.
                    if boundary.get() {
                        let from = *carried_at.get().get_or_insert(rounds.carried());
                        carried_at.set(Some(from));
                        if turn % 4 == 0 {
                            let _ = rounds.try_get((turn / 4 % 4) as u8 + 1);
                        }
                        let toward = crate::host::serve::loop_tests::OWNER_END;
                        let seen = rounds.delivered_since(toward, from) + rounds.in_flight(toward);
                        offered.set(offered.get().max(seen));
                    }
                    // A resumed exit leaves the tenure serving: the case ends a few turns after the result reached
                    // the client.
                    if resumed.get() && outcome.get().is_some() {
                        let at = *done_at.get().get_or_insert(turn);
                        done_at.set(Some(at));
                        if turn >= at + 8 {
                            stop.store(true, Ordering::Release);
                        }
                    }
                },
                |owner, now| {
                    crate::storage::owner_fixture::set_clock(
                        storage,
                        &[Some(super::capture::nanos(now))],
                    );
                    let epochs = [0, 1].map(|peer| owner.session_epoch(PeerId(peer)));
                    let opened = duties.open() == super::Open::Opened;
                    if !stands.get() && opened && pass_idle(&duties) {
                        let session = owner.tenure().get();
                        let named = record_of(&shared).checkpoint;
                        let capture = duties.capture.as_mut().unwrap();
                        match named.is_some_and(|named| named.session == session) {
                            true => stands.set(true),
                            false => (capture.publish_due, capture.start_at) = (true, 0),
                        }
                    }
                    let published = duties.capture.as_ref().unwrap().published;
                    passes.set(passes.get().map(|(at_request, _)| (at_request, published)));
                    if owner.put_results_queued()
                        && requested.is_none()
                        && duties.open() == super::Open::Opened
                        && let Some(read) = duties.read.as_ref()
                    {
                        let bytes = match asked {
                            Asked::Transfer => transfer_request(read.value()),
                            Asked::Restart => restart_request(read.value()),
                        };
                        duties.deliver(&bytes);
                        requested = Some(now);
                        passes.set(Some((published, published)));
                        due = Some(now + cap_us);
                        epochs_before = Some((owner.tenure().target(), epochs));
                        STALE_EPOCH.with(|stale| stale.set(refused));
                    }
                    let owed_before = owner.put_results_queued();
                    let waiting = owed_before && !resumed.get();
                    if requested.is_some() && waiting && now % (2 * round) == 0 {
                        let pages = pages(owner);
                        let page = [0, pages.get() - 1][invalidations % 2];
                        let (key, interval) = entry(key_on(page, pages, invalidations));
                        invalidations += 1;
                        let mut budget = WorkBudget::new(1024);
                        match owner.invalidate_interval(&key, interval, 2, &mut budget) {
                            Ok(_) => admitted += 1,
                            Err(InvalidateError::Closed) => fail(format!(
                                "an INVALIDATE was refused Closed with the result queued, in {:?}",
                                owner.draining()
                            )),
                            Err(_) => {}
                        }
                    }
                    let exit = duties.turn(owner, now);
                    if duties.lane.inline_mut().held() > 0 {
                        held_turns += 1;
                        if held_turns >= HELD_TURNS {
                            duties.lane.inline_mut().release_all();
                        }
                    }
                    let owed = owner.put_results_queued();
                    let stage = owner.draining();
                    let report = owner.authority_report();
                    if requested.is_some() && left.is_none() && report.state != State::Serving {
                        left = Some(Left {
                            at: now,
                            owed: owed_before,
                            cause: report.withdrawal,
                        });
                    }
                    if requested.is_some()
                        && !stage_left
                        && (stage == Some(DrainStage::Mutations) || report.state != State::Serving)
                    {
                        stage_left = true;
                        if owed {
                            fail("RESULT-BEFORE-WITHDRAWAL: the exit left stage 1 beside a queued result".into());
                        }
                    }
                    if boundary.get() && withdrawn_sent.is_none() {
                        withdrawn_sent = Some(owner.report().sent);
                    }
                    if let Some(sent) = withdrawn_sent
                        && owner.report().sent != sent
                    {
                        fail(format!("FP-HAND-04: the old owner sent {} frames after its withdrawal", owner.report().sent - sent));
                        withdrawn_sent = Some(owner.report().sent);
                    }
                    if stage == Some(DrainStage::Fills) && owed {
                        held += 1;
                    }
                    // The link opens after the result waited this many turns of the planned exit, whatever drain
                    // stage they fell in.
                    if requested.is_some() && owed && !resumed.get() {
                        waited += 1;
                        if opens == Opens::InStageOne(waited) {
                            open.set(true);
                        }
                    }
                    if let Some(reason) = super::roll_tests::resumed_reason()
                        && !resumed.get()
                    {
                        resumed.set(true);
                        STALE_EPOCH.with(|stale| stale.set(false));
                        // The sessions are sampled after the turn that resumed.
                        let after = [0, 1].map(|peer| owner.session_epoch(PeerId(peer)));
                        let kept = after[0].is_some()
                            && Some((owner.tenure().target(), after)) == epochs_before;
                        let expected = match refused {
                            true => Resume::Cut,
                            false => Resume::Deadline,
                        };
                        if reason != expected
                            || report.state != State::Serving
                            || report.withdrawal.is_some()
                            || stage.is_some()
                            || !kept
                            || !owed
                        {
                            fail(format!(
                                "the resume: {reason:?}, {:?}, withdrawal {:?}, stage {stage:?}, tenure and sessions \
                                 kept {kept}, result queued {owed}",
                                report.state, report.withdrawal
                            ));
                        }
                        // The request's deadline runs from its receipt; a deadline resume comes on the first turn at
                        // or past it, and a refused Publish resumes before it.
                        let timely = match refused {
                            true => due.is_some_and(|due| now < due),
                            false => due.is_some_and(|due| (due..due + round).contains(&now)),
                        };
                        if !timely {
                            fail(format!("the resume came at {now}; the deadline is {due:?}"));
                        }
                        open.set(opens == Opens::AfterTheResume);
                    }
                    exit
                },
            );
            BOUNDARY.with(|cell| cell.borrow_mut().take());
            STALE_EPOCH.with(|stale| stale.set(false));
            if (opens == Opens::AfterTheResume) != resumed.get() {
                fail(format!(
                    "RESULT-BEFORE-WITHDRAWAL: the exit resumed: {}, after holding stage 1 for {held} turns",
                    resumed.get()
                ));
            }
            if held == 0 {
                fail("the exit never held stage 1 beside the queued result".into());
            }
            if admitted == 0 {
                fail("no INVALIDATE was admitted beside the queued result".into());
            }
            if asked == Asked::Transfer && boundary.get() && offered.get() == 0 {
                fail("no GET was offered to the withdrawn owner".into());
            }
            (served.exit, record_of(&stage.store))
        },
    );
    let c = crate::failover::takeover::tests::c_host();
    let started = super::roll_tests::started_kind();
    let kind = match asked {
        Asked::Transfer => ExitKind::Transfer { target: c },
        Asked::Restart => ExitKind::Restart,
    };
    if started != Some(kind) {
        fail(format!("the exit started as {started:?}"));
    }
    if outcome.get() != Some(UploadOutcome::Published) {
        fail(format!("the client's upload ended {:?}", outcome.get()));
    }
    let ran = passes.get().map(|(at_request, last)| last - at_request);
    if own && ran != Some(0) {
        fail(format!(
            "the passes that published behind the request, over a publication of the tenure: {ran:?}"
        ));
    }
    let (ending, owner, standby, attempts) = match (asked, opens) {
        (Asked::Transfer, Opens::InStageOne(_)) => (Exit::Stopped, c, None, before.attempts + 2),
        (Asked::Restart, Opens::InStageOne(_)) => (
            Exit::Rerun(crate::host::Rerun::Planned),
            before.owner,
            before.standby,
            before.attempts + 1,
        ),
        (_, Opens::AfterTheResume) => (
            Exit::Stopped,
            before.owner,
            before.standby,
            before.attempts + 1,
        ),
    };
    if exit != ending
        || (record.owner, record.standby, record.attempts) != (owner, standby, attempts)
    {
        fail(format!(
            "the tenure ended {exit:?} with the record naming {:?} and standby {:?} at E = {}",
            record.owner, record.standby, record.attempts
        ));
    }
    Beside {
        failures: failures.into_inner(),
        due,
        left,
        exit,
    }
}

/// RESULT-BEFORE-WITHDRAWAL for the transfer and the requested restart: a published fill's first PUT RESULT queued
/// behind blocked egress holds the exit's stage 1, no INVALIDATE is refused `Closed` while it waits, and the exit
/// leaves stage 1 once a send took the result. The transfer then completes, naming the standby owner, and the old owner
/// sends nothing after its withdrawal while GETs toward it are offered; the restart ends `Rerun::Planned` with the
/// owner and standby unchanged.
#[test]
fn a_transfer_holds_stage_one_until_a_queued_put_result_is_sent_and_then_completes() {
    for (asked, own) in [Asked::Transfer, Asked::Restart]
        .into_iter()
        .flat_map(|asked| [(asked, false), (asked, true)])
    {
        let beside = with_cell(&OWN_PUBLICATION, own, || {
            exit_beside_a_queued_result(asked, Opens::InStageOne(40), 1 << 50, false)
        });
        assert!(
            beside.failures.is_empty(),
            "{asked:?}, over a publication of the tenure {own}: {:#?}",
            beside.failures
        );
    }
}

/// The control: a driver that reads no queued result leaves the exit's stage 1 beside one.
#[test]
fn control_a_transfer_that_reads_no_queued_result_leaves_stage_one_beside_it() {
    use super::roll_tests::{Plant, with_plant};
    for asked in [Asked::Transfer, Asked::Restart] {
        let beside = with_plant(Plant::ResultsUnwaited, || {
            exit_beside_a_queued_result(asked, Opens::InStageOne(40), 1 << 50, false)
        });
        let left = "RESULT-BEFORE-WITHDRAWAL: the exit left stage 1 beside a queued result";
        assert!(
            beside.failures.iter().any(|failure| failure == left),
            "{asked:?}: {:#?}",
            beside.failures
        );
    }
}

/// A transfer whose first turn in `Sealed` runs with the capture mutex held: each check of
/// [`BusySeal`](super::roll_tests::BusySeal) that failed, and a failure when the tenure does not end `Stopped` with
/// the record naming the standby owner.
fn transfer_under_a_busy_seal() -> Vec<String> {
    let before = record_of(&warm().0);
    BUSY_SEAL.with(|busy| *busy.borrow_mut() = Some(Default::default()));
    let left = requested(
        (warm(), transfer_request, at_open),
        Answer::Commit,
        super::roll_tests::deadline(),
        |_| {},
    );
    let busy = BUSY_SEAL.with(|busy| busy.borrow_mut().take());
    let mut failures = busy.expect("the harness kept the record").failures();
    if left.exit != Exit::Stopped || Some(left.record.owner) != before.standby {
        failures.push(format!(
            "the transfer ended {:?} naming {:?}",
            left.exit, left.record.owner
        ));
    }
    failures
}

/// FP-HAND-06 under a busy capture mutex: a transfer whose seal, asked on its first turn in `Sealed`, finds the
/// capture mutex held keeps that seal asked, a later turn admits it, and the transfer commits and stops the tenure.
#[test]
fn a_transfer_s_seal_that_finds_the_capture_mutex_held_is_admitted_on_a_later_turn() {
    let failures = transfer_under_a_busy_seal();
    assert!(failures.is_empty(), "{failures:#?}");
}

/// The control: a driver that drops a seal whose try of the capture mutex found it held fails the transfer's check.
#[test]
fn control_a_dropped_seal_under_a_busy_capture_mutex_fails_the_transfer_s_check() {
    use super::roll_tests::{Plant, with_plant};
    let failures = with_plant(Plant::SealDroppedWhenBusy, transfer_under_a_busy_seal);
    assert!(
        failures
            .iter()
            .any(|failure| failure.starts_with("the seal was dropped")),
        "{failures:#?}"
    );
}

/// The control: a driver that reads no queued result in stage 1 and waits in `Sealed` with an acknowledged certify
/// refuses INVALIDATEs `Closed` while the result waits. The Sealed hold alone keeps the transfer from withdrawing
/// beside the result, so the transfer still completes with the client's upload `Published`, which the stage-1 bypass
/// alone does not show.
#[test]
fn control_the_sealed_gate_refuses_invalidates_closed_while_the_result_waits() {
    use super::roll_tests::{Plant, with_plant};
    let failures = with_plant(Plant::SealedGate, || {
        exit_beside_a_queued_result(Asked::Transfer, Opens::InStageOne(40), 1 << 50, false)
    })
    .failures;
    assert!(
        failures.iter().any(|failure| failure
            .starts_with("an INVALIDATE was refused Closed with the result queued")),
        "{failures:#?}"
    );
    assert!(
        !failures
            .iter()
            .any(|failure| failure.starts_with("the client's upload ended")
                || failure.starts_with("the tenure ended")),
        "{failures:#?}"
    );
}

/// Egress blocked to the request's deadline resumes the tenure in place: the reason is `deadline`, admission
/// reopens, the authority stays `Serving` with no withdrawal, and `E`, the sessions and the record's owner and standby
/// are unchanged.
/// The result is sent once egress opens.
#[test]
fn a_transfer_whose_queued_put_result_outlasts_the_deadline_resumes_in_place() {
    for asked in [Asked::Transfer, Asked::Restart] {
        let beside =
            exit_beside_a_queued_result(asked, Opens::AfterTheResume, STAGE_ONE_CAP_US, false);
        assert!(
            beside.failures.is_empty(),
            "{asked:?}: {:#?}",
            beside.failures
        );
        assert_eq!(beside.left, None, "{asked:?}: the authority left Serving");
    }
}

/// The control: a driver whose resume ends the tenure's sessions in the resuming turn fails the sessions-kept check,
/// which samples the sessions after that turn.
#[test]
fn control_a_resume_that_ends_the_sessions_fails_the_sessions_kept_check() {
    use super::roll_tests::{Plant, with_plant};
    let failures = with_plant(Plant::ResumeEndsSessions, || {
        exit_beside_a_queued_result(
            Asked::Transfer,
            Opens::AfterTheResume,
            STAGE_ONE_CAP_US,
            false,
        )
    })
    .failures;
    assert!(
        failures
            .iter()
            .any(|failure| failure.starts_with("the resume: Deadline")
                && failure.contains("tenure and sessions kept false")),
        "{failures:#?}"
    );
}

/// The control: a driver that withdraws where the machine resumes for the deadline ends the tenure with the result
/// unsent and no resume. The authority leaves `Serving` for `Cause::Planned` on the first turn at or past the
/// request's deadline, with the result queued before that turn's duties ran, and the tenure ends `Rerun::Planned`.
#[test]
fn control_a_transfer_that_withdraws_at_the_deadline_abandons_the_queued_result() {
    use super::roll_tests::{Plant, with_plant};
    let round = crate::host::serve::loop_tests::ROUND_US;
    for asked in [Asked::Transfer, Asked::Restart] {
        let beside = with_plant(Plant::DeadlineWithdraws, || {
            exit_beside_a_queued_result(asked, Opens::AfterTheResume, STAGE_ONE_CAP_US, false)
        });
        let failures = &beside.failures;
        let due = beside.due.expect("the request was delivered");
        let left = beside.left.expect("the authority left Serving");
        assert!(
            (due..due + round).contains(&left.at),
            "{asked:?}: withdrew at {} for the deadline {due}",
            left.at
        );
        assert!(left.owed, "{asked:?}: no result waited at the withdrawal");
        assert_eq!(
            left.cause,
            Some(crate::failover::serving::Cause::Planned),
            "{asked:?}"
        );
        assert_eq!(
            beside.exit,
            Exit::Rerun(crate::host::Rerun::Planned),
            "{asked:?}"
        );
        assert!(
            !failures
                .iter()
                .any(|failure| failure.starts_with("the exit never held stage 1")),
            "{asked:?}: {failures:#?}"
        );
        assert!(
            failures
                .iter()
                .any(|failure| failure
                    .starts_with("RESULT-BEFORE-WITHDRAWAL: the exit resumed: false")),
            "{asked:?}: {failures:#?}"
        );
        assert!(
            failures
                .iter()
                .any(|failure| failure.starts_with("the client's upload ended")),
            "{asked:?}: {failures:#?}"
        );
    }
}

/// A Publish the store refuses resumes the exit `cut` before its deadline while a published fill's first PUT RESULT
/// waits, with admission reopened, the authority `Serving` and `E` and the sessions unchanged; the result is sent once
/// egress opens.
#[test]
fn a_refused_publish_beside_a_queued_put_result_resumes_cut_before_the_deadline() {
    for asked in [Asked::Transfer, Asked::Restart] {
        let beside =
            exit_beside_a_queued_result(asked, Opens::AfterTheResume, STAGE_ONE_CAP_US, true);
        assert!(
            beside.failures.is_empty(),
            "{asked:?}: {:#?}",
            beside.failures
        );
    }
}

/// The control: a driver that holds every Publish outcome while a result waits keeps the refused Publish from the
/// machine, so the exit resumes `deadline` at the cap.
#[test]
fn control_a_refused_publish_held_beside_the_queued_result_resumes_deadline() {
    use super::roll_tests::{Plant, with_plant};
    let failures = with_plant(Plant::PublishOutcomesHeld, || {
        exit_beside_a_queued_result(
            Asked::Transfer,
            Opens::AfterTheResume,
            STAGE_ONE_CAP_US,
            true,
        )
    })
    .failures;
    assert!(
        failures
            .iter()
            .any(|failure| failure.starts_with("the resume: Deadline")),
        "{failures:#?}"
    );
}

/// The control: an owner that submits the transfer while still serving keeps sending after the withdrawal boundary,
/// which fails FP-HAND-04's check of the queued-result case.
#[test]
fn control_an_owner_that_emits_after_its_transfer_fails_the_queued_result_case() {
    let failures = with_plant(Plant::EmitAfterTransfer, || {
        exit_beside_a_queued_result(Asked::Transfer, Opens::InStageOne(40), 1 << 50, false)
    })
    .failures;
    assert!(
        failures
            .iter()
            .any(|failure| failure.starts_with("FP-HAND-04: the old owner sent")),
        "{failures:#?}"
    );
}

/// One tenure of the warm volume that accepts a transfer request under a cap of `cap_us` and loses its store from
/// the first turn its drain reads `state`: `outage` says how the store fails, and the outage ends when the tenure
/// resumes. The client keeps up to two GETs of warm objects live throughout, and after the resume the harness
/// publishes one fresh FILL in the same tenure. Returns each check of the store-outage scenario that failed:
/// the tenure resumes in place for `reason`, for a silent store on the first turn at or past the request's
/// deadline, with no withdrawal, `E`, the owner and the client's session unchanged; every GET that ended during
/// the outage completed with its object, and at least one did; and the resumed tenure publishes the FILL.
fn drained_through_a_store_outage(
    state: crate::failover::planned::State,
    outage: Outage,
    reason: crate::failover::report::Resume,
    cap_us: u64,
) -> Vec<String> {
    use crate::failover::planned::Deadline;
    use crate::failover::report::{ExitStatus, Resume};
    let before = record_of(&warm().0);
    OUTAGE.with(|cell| cell.set(Some((state, outage))));
    FILL_AFTER_RESUME.with(|cell| cell.set(true));
    let left = requested(
        (warm(), transfer_request, at_open),
        Answer::Commit,
        Deadline::new(cap_us).unwrap(),
        |_| {},
    );
    OUTAGE.with(|cell| cell.set(None));
    FILL_AFTER_RESUME.with(|cell| cell.set(false));
    DOWN.with(|cell| cell.set(false));
    VOLUME_DOWN.with(|cell| cell.set(false));
    let mut failures = Vec::new();
    if left.resumed != Some(reason) || left.status != Some(ExitStatus::Resumed(reason)) {
        failures.push(format!(
            "the outage resumed: {:?} with the exit {:?}",
            left.resumed, left.status
        ));
    }
    if left.exit != Exit::Stopped || !left.admission_open {
        failures.push(format!(
            "the tenure kept serving: it ended {:?} with admission open {}",
            left.exit, left.admission_open
        ));
    }
    let kept = (before.owner, before.standby, before.attempts + 1);
    if (left.record.owner, left.record.standby, left.record.attempts) != kept {
        failures.push(format!("the record moved: {:?}", left.record));
    }
    if !left.session_kept {
        failures.push("the client's session ended".into());
    }
    let (hits, unserved) = left.gets_down;
    if hits == 0 || unserved != 0 {
        failures.push(format!(
            "hits through the outage: {hits} GETs completed and {unserved} did not"
        ));
    }
    if reason == Resume::Deadline {
        let round = crate::host::serve::loop_tests::ROUND_US;
        let due = left.received_at.map(|at| at + cap_us);
        let on_time =
            (due.zip(left.resumed_at)).is_some_and(|(due, at)| (due..due + round).contains(&at));
        if !on_time {
            failures.push(format!(
                "the resume came at {:?}; the deadline is {due:?}",
                left.resumed_at
            ));
        }
    }
    if left.filled != Some(true) {
        failures.push(format!("the FILL after the resume: {:?}", left.filled));
    }
    failures
}

/// The deadline of the store-outage cases: long enough for a drain to reach its seal, short enough to pass in the
/// tenure's stage.
const OUTAGE_CAP_US: u64 = 400 * crate::host::serve::loop_tests::ROUND_US;

/// RESUME-BEFORE-WITHDRAWAL under a store outage, a store that is unavailable during the drain: a transfer
/// whose store stops answering after fills stop, or after the seal, resumes in place on the first turn at or past
/// its deadline. A store whose requests fail at once resumes the drain `store` at the failed Publish or the failed
/// certify. A store that answers every request but the reads of the volume record, from the seal on, acknowledges
/// the certify; INPUT-ORDER holds that acknowledgment back while no view read the volume record, so the tenure
/// resumes at its deadline and issues no transfer toward a target whose enrollment no view could read. In each row
/// the tenure withdraws nothing, keeps `E`, its owner, its standby and the client's session, completes every GET
/// that ends during the outage, and publishes a fresh FILL after the resume.
#[test]
fn a_store_outage_during_the_drain_resumes_in_place_with_hits_served_throughout() {
    use crate::failover::planned::State;
    use crate::failover::report::Resume;
    for (state, outage, reason) in [
        (State::FillsStopped, Outage::Silent, Resume::Deadline),
        (State::Sealed, Outage::Silent, Resume::Deadline),
        (State::FillsStopped, Outage::Fails, Resume::Store),
        (State::Sealed, Outage::Fails, Resume::Store),
        (State::Sealed, Outage::VolumeUnread, Resume::Deadline),
    ] {
        let failures = drained_through_a_store_outage(state, outage, reason, OUTAGE_CAP_US);
        assert!(failures.is_empty(), "{state:?}, {outage:?}: {failures:#?}");
    }
}

/// The control: a driver that withdraws where the machine resumes for the deadline ends the tenure of the silent
/// outage in a restart, which consumes an `E` and ends the client's session.
#[test]
fn control_a_driver_that_withdraws_at_the_deadline_of_a_store_outage_ends_the_tenure() {
    use crate::failover::planned::State;
    use crate::failover::report::Resume;
    let failures =
        super::roll_tests::with_plant(super::roll_tests::Plant::DeadlineWithdraws, || {
            drained_through_a_store_outage(
                State::FillsStopped,
                Outage::Silent,
                Resume::Deadline,
                OUTAGE_CAP_US,
            )
        });
    assert!(
        failures
            .iter()
            .any(|failure| failure.starts_with("the outage resumed: None")),
        "{failures:#?}"
    );
    assert!(
        failures
            .iter()
            .any(|failure| failure.starts_with("the tenure kept serving: it ended Rerun(Planned)")),
        "{failures:#?}"
    );
}

/// Attaches and enrolls B, a third host, on the warm volume's record by one exact-version write, as the standby
/// enrollment of a second standby leaves it.
fn enroll_b(store: &crate::storage::store::sim::Shared) {
    use crate::failover::records::{ERA, EventKind, Record, RecordedPair, VolumeRecord};
    use crate::failover::takeover::tests::{b_host, b_pair};
    let key = crate::storage::store::Key::Volume(crate::failover::restart::tests::volume_id());
    let item = store.0.borrow().current(&key).cloned().unwrap();
    let mut record = VolumeRecord::decode(&item.value).unwrap();
    let attach = record.push(EventKind::Attach, b_host(), ERA).unwrap();
    record.pairs.push(RecordedPair {
        host: b_host(),
        pair: b_pair(),
        attach,
        limits: None,
    });
    let write = crate::storage::store::Write::Exact {
        expect: item.version,
        value: record.encode(),
    };
    let mut store = store.clone();
    let outcome = crate::storage::store::Store::write(&mut store, &key, &write);
    assert!(
        matches!(outcome, crate::storage::store::Outcome::Committed(_)),
        "B's enrollment commits: {outcome:?}"
    );
}

/// Gives C's live attach on the warm volume the form `Reconciler::end_attach` ends (KEY-PER-ATTACH, BIND-AT-ATTACH),
/// as `record_standby` and `enroll_standby` write it: C's entry takes the record's next number and binds C's
/// instance, and C's recorded pair carries that entry's key. The fixture's other pairs keep their keys.
fn key_c_attach(store: &crate::storage::store::sim::Shared) {
    use crate::failover::attachments::InstanceId;
    use crate::failover::records::{Record, VolumeRecord, attachment_key};
    use crate::failover::takeover::tests::c_host;
    let key = crate::storage::store::Key::Volume(crate::failover::restart::tests::volume_id());
    let item = store.0.borrow().current(&key).cloned().unwrap();
    let mut record = VolumeRecord::decode(&item.value).unwrap();
    let old = record.live(c_host()).expect("C holds a live attach");
    let seq = record.next;
    record.next += 1;
    let at = (record.events.iter()).position(|event| event.seq == old);
    let mut entry = record.events.remove(at.expect("C's entry"));
    (entry.seq, entry.instance) = (seq, Some(InstanceId::new("i-0ccccccccccccccc0").unwrap()));
    record.events.push(entry);
    let pair = (record.pairs.iter_mut()).find(|recorded| recorded.host == c_host());
    let pair = pair.expect("C's recorded pair");
    (pair.attach, pair.pair.key) = (seq, attachment_key(seq).unwrap());
    let write = crate::storage::store::Write::Exact {
        expect: item.version,
        value: record.encode(),
    };
    let outcome = crate::storage::store::Store::write(&mut store.clone(), &key, &write);
    assert!(
        matches!(outcome, crate::storage::store::Outcome::Committed(_)),
        "C's keyed attach commits: {outcome:?}"
    );
}

/// Names `host` the standby of the test shard through the reconciler's production steps: a census reservation of the
/// shard's slot for `host`, with every other host shown lost, then `Reconciler::designate` on the active volume.
fn designate_through_the_reconciler(
    store: &crate::storage::store::sim::Shared,
    host: crate::failover::records::Host,
) {
    use crate::failover::reconcile::{Reconciler, StandbyGate};
    use crate::failover::standbys::{Population, Zone, tests::roomy};
    use crate::storage::store::sim::{AsReconciler, MemLog};
    let client =
        crate::storage::store::Client::open(AsReconciler(store.clone()), MemLog::default());
    let mut reconciler = Reconciler::new(client.unwrap());
    let gate = StandbyGate::qualified();
    let bounds = crate::storage::gate_fixture::bounds_of(crate::storage::gate_fixture::limits());
    let shard = crate::storage::store_tests::shard();
    let slot = reconciler
        .reserve(
            &gate,
            &Population { cap: 1 },
            &bounds,
            Zone(1),
            shard,
            crate::storage::store_tests::target_now(store, shard),
            &roomy(host),
            |_| None,
            |_, _, h| h != host,
        )
        .expect("the census reserves the slot");
    let active = record_of(store).active;
    let designated = reconciler.designate(&gate, &slot, active);
    designated.expect("the designation passes serving on the owner's ended entry");
}

/// The volume record the store holds for the warm volume.
fn volume_of(store: &crate::storage::store::sim::Shared) -> crate::failover::records::VolumeRecord {
    use crate::failover::records::Record;
    let key = crate::storage::store::Key::Volume(crate::failover::restart::tests::volume_id());
    let item = store.0.borrow().current(&key).cloned().unwrap();
    crate::failover::records::VolumeRecord::decode(&item.value).unwrap()
}

/// The reclaim's store: its first write of a volume record is issued and parked in [`PARKED_END`] while `during`
/// runs, and returns the outcome the store gave it when [`Answer::EndedFirst`] committed it inside `during`. Every
/// other request passes through.
struct Parking {
    inner: crate::storage::store::sim::Shared,
    during: Option<Box<dyn FnOnce()>>,
}

impl crate::storage::store::Store for Parking {
    fn read(
        &mut self,
        key: &crate::storage::store::Key,
    ) -> Result<Option<crate::storage::store::Item>, crate::storage::store::Unavailable> {
        self.inner.read(key)
    }

    fn write(
        &mut self,
        key: &crate::storage::store::Key,
        write: &crate::storage::store::Write,
    ) -> crate::storage::store::Outcome {
        let volume = matches!(key, crate::storage::store::Key::Volume(_));
        match self.during.take().filter(|_| volume) {
            Some(during) => {
                PARKED_END.with(|cell| *cell.borrow_mut() = Some((*key, write.clone())));
                during();
                END_OUTCOME
                    .with(Cell::take)
                    .expect("the parked end write committed during the transfer")
            }
            None => self.inner.write(key, write),
        }
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

fn end_again(store: &crate::storage::store::sim::Shared) {
    use crate::failover::reconcile::{Reconciler, StandbyGate};
    use crate::failover::takeover::tests::c_host;
    let client = crate::storage::store::Client::open(
        crate::storage::store::sim::AsReconciler(store.clone()),
        crate::storage::store::sim::MemLog::default(),
    )
    .unwrap();
    let (seq, _) = volume_of(store).latest(c_host()).expect("C's entry");
    let ended = Reconciler::new(client).end_attach(
        &StandbyGate::qualified(),
        crate::storage::store_tests::shard(),
        record_of(store).active,
        c_host(),
        seq,
    );
    assert_eq!(ended.map(|ended| ended.named()), Ok(true));
}

/// The history the transfer's two requests admit, each write through production code but
/// the two designations, which are the fixtures' raw designation write. B is attached and enrolled beside A and C,
/// and the shard record names B standby. The reclaim ([`Reconciler::end_attach`]) reads the shard record, which
/// names B, and the volume record, and issues its end of C's attach. While that write is in flight the shard record
/// comes to name C standby, the owner A accepts a transfer to C, drains, certifies and withdraws, and its transfer
/// job reads the volume record, which still shows C's live, enrolled attach. The end then commits, and the
/// transfer's write commits after it.
///
/// [`Reconciler::end_attach`]: crate::failover::reconcile::Reconciler::end_attach
fn ended_between_the_transfer_s_requests(answer: Answer) -> Requested {
    use crate::failover::reconcile::{Reconciler, StandbyGate};
    use crate::failover::takeover::tests::{b_host, c_host, designate};
    let volume = warm();
    let store = volume.0.clone();
    enroll_b(&store);
    key_c_attach(&store);
    designate(&store, Some(b_host()));
    let slot = Rc::new(std::cell::RefCell::new(None));
    let (filled, designated) = (slot.clone(), store.clone());
    let during = move || {
        designate(&designated, Some(c_host()));
        let left = requested(
            (volume, transfer_request, at_open),
            answer,
            super::roll_tests::deadline(),
            |_| {},
        );
        *filled.borrow_mut() = Some(left);
    };
    let parking = Parking {
        inner: store.clone(),
        during: Some(Box::new(during)),
    };
    let client =
        crate::storage::store::Client::open(parking, crate::storage::store::sim::MemLog::default())
            .unwrap();
    let active = record_of(&store).active;
    let seq = volume_of(&store)
        .live(c_host())
        .expect("C holds a live attach");
    let ended = Reconciler::new(client).end_attach(
        &StandbyGate::qualified(),
        crate::storage::store_tests::shard(),
        active,
        c_host(),
        seq,
    );
    assert_eq!(
        ended,
        Err(crate::failover::reconcile::ReconcileError::Conflict),
        "the transfer moved the shard record ahead of the end's write-back"
    );
    slot.borrow_mut().take().expect("the owner's tenure ran")
}

/// The third host B's takeover of the tenure the record names, through a fencer on the reservation table the
/// outgoing owner left: its result, and the reservation commands it issued.
fn third_takes_over(
    left: &Requested,
) -> (
    Result<(), crate::failover::takeover::Refused>,
    Vec<&'static str>,
) {
    third_takes_over_on(&left.volume, &left.registry)
}

/// [`third_takes_over`] over `volume` and the reservation table `registry`.
fn third_takes_over_on(
    volume: &Volume,
    registry: &crate::storage::gate_fixture::Control,
) -> (
    Result<(), crate::failover::takeover::Refused>,
    Vec<&'static str>,
) {
    use crate::failover::takeover::tests::{b_host, b_pair, stored_b, takeover_of};
    let before = crate::host::fencer_tests::commands(registry).len();
    let (disk, _control) = crate::host::serve::tests::host_over(registry, &volume.1, b_pair());
    let arena = crate::storage::gate_fixture::arena_with(16, 9);
    let clock = crate::storage::gate_fixture::Ticking::default();
    let mut fencer = crate::host::fencer_tests::fencer_of(disk, b_pair(), &arena, &clock);
    let taken = takeover_of(&volume.0, b_host())
        .run(
            &mut crate::storage::store_tests::client(&volume.0),
            &stored_b(),
            &mut fencer,
        )
        .map(drop);
    let issued = crate::host::fencer_tests::commands(registry)[before..].to_vec();
    (taken, issued)
}

#[test]
fn an_end_s_write_back_ahead_of_the_transfer_s_write_refuses_it_and_the_owner_restarts_once() {
    use crate::failover::records::EventKind;
    use crate::failover::report::{ExitStatus, Restart};
    use crate::failover::takeover::tests::c_host;
    let before = record_of(&warm().0);
    let left = ended_between_the_transfer_s_requests(Answer::ConfirmedFirst);
    assert_eq!(left.exit, Exit::Rerun(crate::host::Rerun::Planned));
    assert_eq!(
        (left.record.owner, left.record.standby, left.record.attempts),
        (before.owner, Some(c_host()), before.attempts + 1)
    );
    assert_eq!(
        left.status,
        Some(ExitStatus::Restarting(Restart::TransferRefused))
    );
    let volume = volume_of(&left.volume.0);
    let (_, latest) = volume.latest(c_host()).expect("C's entry");
    assert_eq!(latest.kind, EventKind::Ended);
}

/// ENDED-GRANTS-NOTHING across the transfer's two requests: an end of the target's attach
/// that commits after the transfer job's volume read and before its shard write is not refused, and the committed
/// record names the ended target C owner at `E + 1` with no standby. C gets no tenure from it: its restart refuses
/// `Local(Ended)` at its record reads, issues no device command, requests no flip and parks. The volume and its
/// generation stay, C's pair stays recorded, and the detach witness refuses while it is. The shard gets an owner
/// again by the ordinary standby path over C's tenure: a designation of the attached, enrolled third host B, and
/// B's takeover, whose step 1 admits C's pair on its ended entry and whose Report #1 admits the reservation the
/// outgoing owner A still holds. B's tenure then serves every object A held.
///
/// Control: with C's pair gone from the record, as an end that dropped the pair it ends would leave it, B's
/// takeover refuses at step 1 with no write and no device command, and the shard keeps no path to an owner.
#[test]
fn an_attach_end_between_the_transfer_s_two_requests_names_the_ended_target_and_a_third_host_takes_over()
 {
    use super::step_tests::{Choices, Reached, run_cycle_as, warm_objects};
    use crate::failover::reconcile::{ReconcileError, Reconciler};
    use crate::failover::records::{EventKind, Record, VolumeState};
    use crate::failover::restart::{Check, Local};
    use crate::failover::standbys::Zone;
    use crate::failover::takeover::tests::{b_host, c_host, designate};
    use crate::host::recover::Recovery;
    use crate::host::{Refusal, recover_tests::Identity};
    let before = record_of(&warm().0);
    for dropped in [false, true] {
        let left = ended_between_the_transfer_s_requests(Answer::EndedFirst);
        let store = left.volume.0.clone();
        let label = format!("pair dropped {dropped}");

        // The transfer committed over the end, and the reclaim's witness reports the name it read after its write.
        assert_eq!(left.exit, Exit::Stopped, "{label}");
        let kept = |record: &ShardRecord| (record.generation, record.active);
        assert_eq!(kept(&left.record), kept(&before), "{label}");
        assert_eq!(
            (left.record.owner, left.record.standby, left.record.attempts),
            (c_host(), None, before.attempts + 2),
            "{label}: the record names the ended target"
        );
        let volume = volume_of(&store);
        let (_, latest) = volume.latest(c_host()).expect("C's entry");
        assert_eq!(latest.kind, EventKind::Ended, "{label}");
        assert!(volume.live(c_host()).is_none(), "{label}");
        assert!(
            volume
                .pairs
                .iter()
                .any(|recorded| recorded.host == c_host()),
            "{label}: the end keeps C's pair recorded"
        );
        assert_eq!(volume.state, VolumeState::Active, "{label}");

        // C's restart: its own entry is ended, so it refuses at its record reads and parks.
        let commands = crate::host::fencer_tests::commands(&left.registry).len();
        let standby = Identity::standby();
        let (disk, _control) =
            crate::host::serve::tests::host_over(&left.registry, &left.volume.1, standby.pair);
        let arena = crate::storage::gate_fixture::arena_with(16, 9);
        let clock = crate::storage::gate_fixture::Ticking::default();
        let recovery = crate::host::recover_tests::restarted_as(
            standby,
            &store,
            (disk, &arena, &clock),
            Box::new(crate::storage::gate_fixture::ZeroClock),
        );
        let exit = match recovery {
            Recovery::Ended(ended) => ended.exit,
            Recovery::Tenure(_) => panic!("{label}: an ended attach acquired a tenure"),
            Recovery::Waits => panic!("{label}: the record names C owner"),
        };
        assert_eq!(
            exit,
            Exit::Refused(Refusal::Restart(Check::Local(Local::Ended))),
            "{label}"
        );
        assert!(exit.parks(), "{label}");
        assert_eq!(
            crate::host::fencer_tests::commands(&left.registry).len(),
            commands,
            "{label}: C issued no reservation command"
        );
        assert_eq!(record_of(&store), left.record, "{label}: C wrote nothing");

        // DETACH-AFTER-DROP: C's attachment stays attached while its pair is recorded.
        let mut reclaim = Reconciler::new(crate::storage::store_tests::client(&store));
        assert_eq!(
            reclaim
                .detachable(
                    Zone(1),
                    &record_of(&store),
                    volume.volume,
                    c_host(),
                    &[],
                    &[]
                )
                .map(drop),
            Err(ReconcileError::Conflict),
            "{label}"
        );

        if dropped {
            // The control: the record as an end that dropped the ended pair would leave it.
            let key = crate::storage::store::Key::Volume(volume.volume);
            let item = store.0.borrow().current(&key).cloned().unwrap();
            let mut record = volume.clone();
            record.pairs.retain(|recorded| recorded.host != c_host());
            let write = crate::storage::store::Write::Exact {
                expect: item.version,
                value: record.encode(),
            };
            let _ = crate::storage::store::Store::write(&mut store.clone(), &key, &write);
        }

        // The reconciler's designation of the attached, enrolled third host over C's tenure, through its census
        // reservation and `Reconciler::designate`, whose `serving` check admits C's pair on its ended entry; then
        // B's takeover. In the control the same check refuses, with C's pair gone, and the fixture's raw write
        // designates B so the takeover's own refusal shows.
        if dropped {
            designate(&store, Some(b_host()));
        } else {
            designate_through_the_reconciler(&store, b_host());
            crate::failover::takeover::tests::fence_owner(&store);
        }
        let (taken, issued) = third_takes_over(&left);
        if dropped {
            let refused = taken.expect_err("control: no pair recorded for the predecessor");
            assert!(issued.is_empty(), "control: {issued:?}");
            assert_eq!(
                record_of(&store).owner,
                c_host(),
                "control: the takeover wrote nothing: {refused:?}"
            );
            continue;
        }
        taken.unwrap_or_else(|refused| panic!("B's takeover refused {refused:?}"));
        assert_eq!(
            issued,
            ["report", "register", "lineage", "report"],
            "B registered and preempted the reservation the outgoing owner still held"
        );
        let taken = record_of(&store);
        assert_eq!(kept(&taken), kept(&before), "no flip and no new generation");
        assert_eq!(
            (taken.owner, taken.standby, taken.attempts),
            (b_host(), None, before.attempts + 3)
        );
        assert_eq!(volume_of(&store).state, VolumeState::Active);
        let mut held = warm_objects();
        let (mut choices, mut reached) = (Choices::of(1), Reached::default());
        crate::host::serve::tests::inline(|| {
            run_cycle_as(
                (Identity::third(), left.registry.clone()),
                left.volume.clone(),
                (&mut held, &mut choices, &mut reached),
                None,
            )
            .map(drop)
        })
        .unwrap_or_else(|failure| panic!("B's tenure: {failure}"));
        assert_eq!(record_of(&store).owner, b_host());
    }
}

/// One seed's handoff to a target whose host is lost after the committed transfer and before its device steps:
/// the owner A serves the warm objects, mutates, accepts a transfer to its named
/// standby C and transfers. C never runs. The reconciler's designation names the attached, enrolled third host B
/// standby over C's tenure, B takes the shard over, and B's next tenure serves exactly the objects A acknowledged.
/// With `released`, A's registration is removed at its exit, as a release by the predecessor would remove it.
/// Returns the records before A's tenure, after its transfer and after B's tenure, or the first step that failed.
fn handed_to_a_lost_target(seed: u64, released: bool) -> Result<[ShardRecord; 3], String> {
    use super::roll_tests::Trigger;
    use super::step_tests::{Choices, Reached, run_cycle_as, warm_objects};
    use crate::failover::takeover::tests::{b_host, designate};
    use crate::host::recover_tests::Identity;
    let volume = crate::host::serve::tests::warm_volume_certified(0);
    enroll_b(&volume.0);
    let before = record_of(&volume.0);
    let registry = own_alone();
    let mut held = warm_objects();
    let _run = crate::storage::device::sim::Run::hold(seed);
    let (mut choices, mut reached) = (Choices::of(seed), Reached::default());
    crate::host::serve::tests::inline(|| {
        let (volume, _, _) = run_cycle_as(
            (Identity::owner(), registry.clone()),
            volume,
            (&mut held, &mut choices, &mut reached),
            Some(Trigger::Transfer),
        )?;
        let handed = record_of(&volume.0);
        if released {
            registry.borrow_mut().entries.clear();
        }
        designate(&volume.0, Some(b_host()));
        crate::failover::takeover::tests::fence_owner(&volume.0);
        let (taken, issued) = third_takes_over_on(&volume, &registry);
        taken.map_err(|refused| {
            format!("B's takeover refused {refused:?} after the commands {issued:?}")
        })?;
        if issued != ["report", "register", "lineage", "report"] {
            return Err(format!("B's takeover issued {issued:?}"));
        }
        let (volume, _, _) = run_cycle_as(
            (Identity::third(), registry.clone()),
            volume,
            (&mut held, &mut choices, &mut reached),
            None,
        )?;
        Ok([before, handed, record_of(&volume.0)])
    })
}

/// HOST-LOSS-KEEPS-VOLUME and `HandoffCutIsExact` after the target's loss: the transfer leaves the record naming C
/// owner at A's `E + 1` with no standby; with C's host lost before any of its device steps, a designated third
/// host's takeover commits at `E + 2` over C's tenure, preempts the reservation A still holds, and its tenure
/// serves every FILL and INVALIDATE A acknowledged, on the same generation and the same active volume.
///
/// Control (`release-by-predecessor` for the third host): with A's registration removed at its exit, nobody holds
/// at B's Report #1 and its takeover refuses with no Register and no preempt.
#[test]
fn a_target_lost_after_the_committed_transfer_is_succeeded_warm_by_a_designated_third_host() {
    use crate::failover::takeover::tests::{b_host, c_host};
    for seed in [3, 7] {
        let [before, handed, after] =
            handed_to_a_lost_target(seed, false).unwrap_or_else(|failure| panic!("{failure}"));
        let kept = |record: &ShardRecord| (record.generation, record.active);
        assert_eq!(kept(&handed), kept(&before), "seed {seed}");
        assert_eq!(
            (handed.owner, handed.standby, handed.attempts),
            (c_host(), None, before.attempts + 2),
            "seed {seed}: A's restart bumped once and its transfer consumed the next E"
        );
        assert_eq!(kept(&after), kept(&before), "seed {seed}: no flip");
        assert_eq!(
            (after.owner, after.attempts),
            (b_host(), handed.attempts + 2),
            "seed {seed}: B's takeover and its next tenure's bump"
        );
    }
    let failure = handed_to_a_lost_target(3, true)
        .expect_err("control: nobody holds the reservation at B's Report #1");
    assert!(
        failure.contains("Holder(Unresolved)")
            && failure.contains("after the commands [\"report\"]"),
        "{failure}"
    );
}

/// A transfer after a published wire fill whose first PUT RESULT the transport took and the link then lost
/// (the case RESULT-BEFORE-WITHDRAWAL leaves). The client of the owner's stage uploads an empty
/// object over the wire; once it holds the owner's READY the link toward it loses every datagram when `lost`, so the
/// result the owner sends, and each replay the client's resent PREPARE asks for, never arrives. The owner then
/// receives a transfer request, which no queued result holds, and transfers the shard to C. The client's rounds run
/// on after the owner stopped until its upload settles. A second stage runs C's restart and tenure over the same
/// store, media and reservation table, with a second client of the same peer and boot nonce on C's own link: a GET
/// of the uploaded key, then a PUT of the same key and version, the application's retry.
///
/// Returns each check that failed: the transfer completes naming C; the old upload settles `Unknown` when the
/// result was lost and `Published` when the link stayed whole, the sibling; at C the GET hits, C holds no queued
/// result until the retry publishes its own, and the retry's outcome is `Published` in C's session.
fn transfer_after_a_lost_put_result(lost: bool) -> Vec<String> {
    use super::step_tests::{NEVER, STEP_US, step_duties_for, step_duties_on};
    use crate::failover::planned::ExitKind;
    use crate::net::link::Faults;
    use crate::net::{Outcome as Fetched, SessionState, UploadOutcome};
    use crate::storage::CacheVersion;
    use std::cell::RefCell;
    use std::sync::atomic::Ordering;

    const FILLED: u8 = 200;
    let round = crate::host::serve::loop_tests::ROUND_US;
    super::roll_tests::reset();
    let failures = RefCell::new(Vec::<String>::new());
    let fail = |failure: String| failures.borrow_mut().push(failure);
    let losing = Faults {
        loss: 100,
        ..Faults::default()
    };
    let before = record_of(&warm().0);
    let (exit, record, settled, volume, registry) = crate::host::serve::loop_tests::staged_over_on(
        warm(),
        own_alone(),
        || crate::storage::warm_sim::storage(1),
        |mut stage| {
            let policy = Some(super::capture_tests::policy_every(NEVER));
            let mut duties = step_duties_on(&stage, stage.store.clone(), policy, STEP_US)
                .requesting(key(), super::roll_tests::deadline());
            let storage = stage.storage;
            let upload = Cell::new(None);
            let prepared = Cell::new(false);
            let (mut published, mut handed, mut requested) = (false, false, false);
            let mut reader = storage.register().expect("a registration");
            let (served, _) = stage.serve_until(
                |rounds, turn, _| {
                    let now = turn * round;
                    let mut client = rounds.client.borrow_mut();
                    if upload.get().is_none() && client.state() == SessionState::Active {
                        let key = crate::storage::warm_sim::object_key(FILLED);
                        upload.set(client.put(key, CacheVersion(0), now, 30_000_000).ok());
                    }
                    if let Some(id) = upload.get()
                        && !prepared.get()
                        && client.prepare(id, 0, 0, 60_000).is_ok()
                    {
                        prepared.set(true);
                        if lost {
                            rounds.fault_toward_client(losing);
                        }
                    }
                },
                |owner, now| {
                    crate::storage::owner_fixture::set_clock(
                        storage,
                        &[Some(super::capture::nanos(now))],
                    );
                    // The fill published once the index serves its key, and its result was handed to the
                    // transport once no first-time result waits in the reply rings on a later turn.
                    handed |= published && !owner.put_results_queued();
                    let key = crate::storage::warm_sim::object_key(FILLED);
                    let mut budget = crate::storage::WorkBudget::new(1 << 16);
                    published |= reader.lookup(&key, 4, &mut budget).is_ok();
                    if handed
                        && !requested
                        && duties.open() == super::Open::Opened
                        && let Some(read) = duties.read.as_ref()
                    {
                        duties.deliver(&transfer_request(read.value()));
                        requested = true;
                    }
                    duties.turn(owner, now)
                },
            );
            if !handed || !requested {
                fail(format!(
                    "premise: the fill published {published}, its result was handed to the transport \
                         {handed}, and the transfer was requested {requested}"
                ));
            }
            // The owner stopped; the client polls on until its resends run out or the result it holds settles
            // the upload.
            let mut settled = None;
            for _ in 0..4_000 {
                settled =
                    (upload.get()).and_then(|id| stage.rounds.client.borrow().put_outcome(id));
                if settled.is_some() {
                    break;
                }
                stage.rounds.round();
            }
            (
                served.exit,
                record_of(&stage.store),
                settled,
                (stage.store.clone(), stage.media.clone()),
                stage.registry.clone(),
            )
        },
    );
    let c = crate::failover::takeover::tests::c_host();
    let started = super::roll_tests::started_kind();
    if started != Some(ExitKind::Transfer { target: c })
        || exit != Exit::Stopped
        || (record.owner, record.standby, record.attempts) != (c, None, before.attempts + 2)
    {
        fail(format!(
            "the transfer: started {started:?}, ended {exit:?}, the record names {:?} at E = {}",
            record.owner, record.attempts
        ));
    }
    let expected = match lost {
        true => UploadOutcome::Unknown,
        false => UploadOutcome::Published,
    };
    if settled != Some(expected) {
        fail(format!(
            "the upload whose result was lost: {lost} settled {settled:?}"
        ));
    }
    // The target: C's restart through its lineage arm, then its tenure with a client of the same peer.
    let identity = crate::host::recover_tests::Identity::standby();
    crate::host::serve::tests::inline(|| {
        crate::host::serve::loop_tests::staged_restart_as(
            identity,
            (volume, registry),
            |mut stage| {
                let policy = Some(super::capture_tests::policy_every(NEVER));
                let mut duties = step_duties_for(&stage, policy, identity.host);
                let storage = stage.storage;
                let (mut got, mut hit) = (None, None::<Fetched>);
                let (mut retry, mut retried) = (None, None::<UploadOutcome>);
                let (mut prepared, mut early) = (false, false);
                let done = Cell::new(false);
                let begun = Cell::new(false);
                stage.serve_until(
                    |rounds, turn, stop| {
                        let now = turn * round;
                        if rounds.client.borrow().state() != SessionState::Active {
                            return;
                        }
                        if got.is_none() {
                            got = rounds.try_get(FILLED).ok();
                        }
                        if let Some(id) = got
                            && hit.is_none()
                        {
                            hit = rounds.fetched(id, &mut Vec::new());
                        }
                        let mut client = rounds.client.borrow_mut();
                        if hit.is_some() && retry.is_none() {
                            let key = crate::storage::warm_sim::object_key(FILLED);
                            retry = client.put(key, CacheVersion(0), now, 30_000_000).ok();
                            begun.set(retry.is_some());
                        }
                        if let Some(id) = retry {
                            prepared = prepared || client.prepare(id, 0, 0, 60_000).is_ok();
                            retried = client.put_outcome(id);
                        }
                        if retried.is_some() || turn > 6_000 {
                            done.set(true);
                            stop.store(true, Ordering::Release);
                        }
                    },
                    |owner, now| {
                        crate::storage::owner_fixture::set_clock(
                            storage,
                            &[Some(super::capture::nanos(now))],
                        );
                        early |= !begun.get() && owner.put_results_queued();
                        duties.turn(owner, now)
                    },
                );
                if hit != Some(Fetched::Complete) {
                    fail(format!(
                        "the GET of the uploaded key at the target ended {hit:?}"
                    ));
                }
                if early {
                    fail("the target queued a PUT RESULT before any PUT of its own session".into());
                }
                if retried != Some(UploadOutcome::Published) {
                    fail(format!("the retry at the target settled {retried:?}"));
                }
            },
        )
    });
    failures.into_inner()
}

/// The limit of RESULT-BEFORE-WITHDRAWAL, over the wire: a published fill's first PUT RESULT
/// that the transport took and the link lost holds no transfer, and the client's upload settles `Unknown`, never
/// `Published` and never a failure. The object is in the cut: a GET at the target hits. The target holds no result
/// of the old session to replay, so the retry, a PUT of the same key and version in the target's session, settles
/// by its own publication. The sibling with a whole link settles the same upload `Published` before the transfer.
///
/// The layer: one client drives the PUT over the wire at the outgoing owner, and a second client of the same peer
/// and boot nonce drives the GET and the retry over the wire at the target; the staged harness holds one owner and
/// one client for each stage, so no single client object spans both hosts.
#[test]
fn a_put_result_lost_before_the_transfer_leaves_the_upload_unknown_and_the_object_served_by_the_target()
 {
    for lost in [true, false] {
        let failures = transfer_after_a_lost_put_result(lost);
        assert!(failures.is_empty(), "lost {lost}: {failures:#?}");
    }
}

#[test]
fn a_request_the_ledger_refuses_starts_no_exit() {
    use crate::failover::report::{ExitStatus, Resume};
    let before = record_of(&warm().0);
    let stale: Request = |record| {
        let earlier = ShardRecord {
            attempts: record.attempts - 1,
            ..*record
        };
        transfer_request(&earlier)
    };
    let left = with_cell(&STOP_AT, Some(600), || {
        requested(
            (warm(), stale, at_open),
            Answer::Commit,
            super::roll_tests::deadline(),
            |_| {},
        )
    });
    assert_eq!(bindings(), [Binding::Stale]);
    assert_eq!(super::roll_tests::starts(), 0, "no machine started");
    assert_eq!(
        (left.started, left.resumed, left.status),
        (None, None, None)
    );
    assert!(!left.drained && left.exit == Exit::Stopped);
    assert_eq!(
        (left.record.owner, left.record.attempts),
        (before.owner, before.attempts + 1)
    );

    let unnamed = warm();
    crate::failover::takeover::tests::designate(&unnamed.0, None);
    let mut again = false;
    let left = requested_with(
        (unnamed, restart_request, at_open),
        Answer::Commit,
        Built::BOTH,
        super::roll_tests::deadline(),
        |_| {},
        |slot| {
            if !again && super::roll_tests::resumed_reason().is_some() {
                let duties = slot.as_mut().unwrap();
                let record = *duties.read.as_ref().unwrap().value();
                duties.deliver(&restart_request(&record));
                let mut early = PlannedRequest {
                    kind: Kind::Restart,
                    operation: ExitOperation::new([9; 16]).unwrap(),
                    sequence: Sequence::of(1, 0),
                    shard: record.shard,
                    generation: record.generation,
                    attempts: record.attempts,
                    owner: record.owner,
                    deadline_us: NonZeroU32::new(u32::MAX).unwrap(),
                };
                duties.deliver(&encode(&early, &key()));
                early.sequence = Sequence::of(1, 1);
                duties.deliver(&encode(&early, &key()));
                again = true;
            }
        },
    );
    assert!(again, "the first request resumed");
    assert_eq!(
        bindings(),
        [
            Binding::Accept,
            Binding::Repeat,
            Binding::LowSequence,
            Binding::LowSequence
        ]
    );
    assert_eq!(
        super::roll_tests::starts(),
        1,
        "only the accepted request started a machine"
    );
    assert_eq!(left.status, Some(ExitStatus::Resumed(Resume::Store)));
    assert_eq!(left.record.attempts, before.attempts + 1);
}

/// A control plane that counts its listings and lists the owner's and the standby's attachments.
struct CountedPlane(std::sync::Arc<std::sync::atomic::AtomicU32>);

impl crate::failover::attachments::ControlPlane for CountedPlane {
    fn attachments(
        &mut self,
        _: &crate::failover::records::VolumeId,
    ) -> Result<Vec<String>, crate::failover::attachments::Unlisted> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(super::view_tests::clean_listing())
    }
}

/// TRANSFER-OFF-POLL's wait gate, both halves: while the withdrawn owner's transfer waits on the lane, the duties
/// submit no View and no Listing, though both periods are due on every held turn. The tenure lists while it serves,
/// so the plane is installed, and the transfer then commits and ends the incarnation `Stopped`.
#[test]
fn no_view_and_no_listing_is_submitted_while_the_transfer_waits_on_the_lane() {
    use std::sync::atomic::Ordering;
    let listings = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
    let (installed, counted) = (listings.clone(), listings.clone());
    let held_listings = Cell::new(None::<(u32, u32)>);
    let left = holding(HELD_TURNS, || {
        requested_with(
            (warm(), transfer_request, at_open),
            Answer::Commit,
            Built::BOTH,
            super::roll_tests::deadline(),
            |slot| {
                let plane = crate::host::lane::Plane(Box::new(CountedPlane(installed)));
                slot.as_mut().unwrap().plane = Some(plane);
            },
            |slot| {
                let duties = slot.as_mut().unwrap();
                if duties.lane.inline_mut().held() > 0 {
                    // Both periods are due on this turn.
                    (duties.view_at, duties.listing_at) = (0, 0);
                    let now = counted.load(Ordering::Relaxed);
                    let (first, _) = held_listings.get().unwrap_or((now, now));
                    held_listings.set(Some((first, now)));
                }
            },
        )
    });
    assert_eq!(left.exit, Exit::Stopped);
    assert_eq!(left.held, (HELD_TURNS, true));
    assert!(
        listings.load(Ordering::Relaxed) > 0,
        "premise: the serving tenure listed its attachments"
    );
    let (first, last) = held_listings
        .get()
        .expect("the transfer's completion was held");
    assert_eq!(
        last, first,
        "no Listing is submitted ahead of the waiting transfer"
    );
    assert_eq!(
        left.views_while_held, 0,
        "no View is submitted ahead of the waiting transfer"
    );
}

/// TRANSFER-OFF-POLL's fallback with no write issued: a tenure that reaches its withdrawal with the standby gate
/// away withdraws for `Cause::Planned`, closes, submits no transfer and records no handoff, and ends in its one
/// same-host restart with the exit restarting for a refused transfer. The record keeps the tenure and its standby,
/// and the owner issues no reservation command from the withdrawal on.
#[test]
fn a_withdrawal_with_no_gate_issues_no_transfer_and_restarts_once() {
    use crate::failover::planned::State;
    use crate::failover::report::{ExitStatus, Restart};
    let before = record_of(&warm().0);
    let mut taken = false;
    let left = requested_with(
        (warm(), transfer_request, at_open),
        Answer::Commit,
        Built::BOTH,
        super::roll_tests::deadline(),
        |_| {},
        |slot| {
            let duties = slot.as_mut().unwrap();
            if !taken && duties.planned_state() == Some(State::Sealed) {
                taken = duties.standby.take().is_some();
            }
        },
    );
    assert!(taken, "the drain reached its seal with the gate home");
    assert_eq!(left.exit, Exit::Rerun(crate::host::Rerun::Planned));
    assert_eq!(
        left.status,
        Some(ExitStatus::Restarting(Restart::TransferRefused))
    );
    assert_eq!(left.transfer_entry, None, "no handoff was recorded");
    assert_eq!(
        (left.record.owner, left.record.standby, left.record.attempts),
        (before.owner, before.standby, before.attempts + 1),
        "no transfer was written"
    );
    assert_eq!(
        (left.commands_after, left.medium_after, left.sends_after),
        (Some(0), Some(0), Some(0))
    );
}

/// The owner's one request intake through the link: duties built with both `linked` and `requesting` take the
/// requests the inbox delivered, in delivery order, at the start of the turn. A forged request, the authentic bytes
/// with one tag bit flipped, delivered ahead of the authentic one hides nothing: the authentic request binds
/// `Accept` and transfers the shard, the forged one binds nothing, and `take_request` holds no request, since the
/// duties took both.
#[test]
fn linked_duties_take_each_request_the_inbox_delivered_and_a_forged_one_hides_nothing() {
    use crate::host::link::{Inbound, Link, Request as Delivered};
    let link: &'static Link = Box::leak(Box::default());
    let mut sent = false;
    let left = requested_with(
        (warm(), transfer_request, |_| false),
        Answer::Commit,
        Built::BOTH,
        super::roll_tests::deadline(),
        |slot| {
            let duties = slot.take().unwrap().linked(super::Linked {
                link,
                run: crate::host::link::tests::run(7),
                status_us: super::tests::TEST_VIEW_US,
                recovery: Some(crate::failover::report::RecoveryStatus::NO_ATTEMPT),
                ended: None,
            });
            *slot = Some(duties);
        },
        |slot| {
            let duties = slot.as_mut().unwrap();
            if sent || duties.open() != super::Open::Opened {
                return;
            }
            let Some(read) = duties.read.as_ref() else {
                return;
            };
            let authentic = transfer_request(read.value());
            let mut forged = authentic.clone();
            *forged.last_mut().unwrap() ^= 1;
            for bytes in [forged, authentic] {
                let request = Delivered::new(&bytes).expect("a request of the wire length");
                assert!(link.inbox.deliver(Inbound::Request(request)));
            }
            sent = true;
            assert_eq!(duties.take_request(), None);
        },
    );
    assert!(sent, "the tenure opened");
    assert_eq!(bindings(), [Binding::Accept]);
    assert_eq!(left.exit, Exit::Stopped);
    assert_eq!(
        left.record.owner,
        crate::failover::takeover::tests::c_host(),
        "the delivered request transferred the shard"
    );
}

/// When the store applies the transfer write it parked, relative to the outgoing owner's next bump.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lands {
    /// After the next incarnation's step-1 shard read and before its bump.
    BeforeTheBump,
    /// After the next incarnation's acknowledged bump.
    AfterTheBump,
}

/// The store of the outgoing owner's next incarnation: its first shard-record write is the restart's bump, and the
/// parked transfer write of `inner` is released directly before or directly after it.
struct Releasing {
    inner: crate::storage::store::sim::Shared,
    lands: Option<Lands>,
    released: Rc<std::cell::RefCell<Vec<crate::storage::store::Outcome>>>,
}

impl crate::storage::store::Store for Releasing {
    fn read(
        &mut self,
        key: &crate::storage::store::Key,
    ) -> Result<Option<crate::storage::store::Item>, crate::storage::store::Unavailable> {
        self.inner.read(key)
    }

    fn write(
        &mut self,
        key: &crate::storage::store::Key,
        write: &crate::storage::store::Write,
    ) -> crate::storage::store::Outcome {
        let bump = matches!(key, crate::storage::store::Key::Shard(_));
        match self.lands.take_if(|_| bump) {
            Some(Lands::BeforeTheBump) => {
                *self.released.borrow_mut() = self.inner.release();
                self.inner.write(key, write)
            }
            Some(Lands::AfterTheBump) => {
                let outcome = self.inner.write(key, write);
                *self.released.borrow_mut() = self.inner.release();
                outcome
            }
            None => self.inner.write(key, write),
        }
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

/// One owner after a parked transfer write (FP-HAND-07 at the hosts): the transfer's reply is lost with its write
/// still parked at the store, so the withdrawn owner reads its own tenure and ends in one same-host restart, the
/// record unchanged. The parked write then lands on one side of that restart's bump, and each host's real recovery
/// runs over the result. Landing before the bump, the transfer commits, the restart's bump fails its version
/// condition and holds with no command after Report #1, the target's restart activates through its lineage arm and
/// serves the cut, and the outgoing owner's next restart reads itself deposed. Landing after the acknowledged bump,
/// the transfer fails its condition, the outgoing owner's restart is the tenure, and the target's restart reads
/// itself deposed with no device command.
#[test]
fn a_parked_transfer_write_leaves_one_serving_host_on_either_side_of_the_owner_s_next_bump() {
    use super::step_tests::{Choices, Reached, cycle, warm_objects};
    use crate::failover::report::{ExitStatus, Restart};
    use crate::host::recover::Recovery;
    use crate::host::recover_tests::{Identity, restarted_as, restarted_over};
    use crate::storage::store::{Outcome, Refusal};
    let before = record_of(&warm().0);
    let c = crate::failover::takeover::tests::c_host();
    for lands in [Lands::BeforeTheBump, Lands::AfterTheBump] {
        let left = requested(
            (warm(), transfer_request, at_open),
            Answer::Parked,
            super::roll_tests::deadline(),
            |_| {},
        );
        let store = left.volume.0.clone();
        assert_eq!(
            left.exit,
            Exit::Rerun(crate::host::Rerun::Planned),
            "{lands:?}"
        );
        assert_eq!(
            left.status,
            Some(ExitStatus::Restarting(Restart::TransferUnknown)),
            "{lands:?}"
        );
        assert_eq!(
            (left.record.owner, left.record.standby, left.record.attempts),
            (before.owner, before.standby, before.attempts + 1),
            "{lands:?}: the transfer is parked"
        );
        assert_eq!(store.0.borrow().parked().len(), 1, "{lands:?}");

        // The outgoing owner's next incarnation, with the parked write landing beside its bump.
        let released = Rc::new(std::cell::RefCell::new(Vec::new()));
        let releasing = Releasing {
            inner: store.clone(),
            lands: Some(lands),
            released: released.clone(),
        };
        let owner = Identity::owner();
        let commands = crate::host::fencer_tests::commands(&left.registry).len();
        let (disk, _control) =
            crate::host::serve::tests::host_over(&left.registry, &left.volume.1, owner.pair);
        let arena = crate::storage::gate_fixture::arena_with(16, 9);
        let clock = crate::storage::gate_fixture::Ticking::default();
        let recovery = restarted_over(
            owner,
            (releasing, crate::host::recover_tests::reached_over(&store)),
            (disk, &arena, &clock),
            Box::new(crate::storage::gate_fixture::ZeroClock),
            &mut crate::failover::report::RecoveryStatus::NO_ATTEMPT.clone(),
        );
        let issued = crate::host::fencer_tests::commands(&left.registry)[commands..].to_vec();
        let restart_of = |identity: Identity| {
            let commands = crate::host::fencer_tests::commands(&left.registry).len();
            let (disk, _control) =
                crate::host::serve::tests::host_over(&left.registry, &left.volume.1, identity.pair);
            let arena = crate::storage::gate_fixture::arena_with(16, 9);
            let clock = crate::storage::gate_fixture::Ticking::default();
            let recovery = restarted_as(
                identity,
                &store,
                (disk, &arena, &clock),
                Box::new(crate::storage::gate_fixture::ZeroClock),
            );
            let exit = match recovery {
                Recovery::Ended(ended) => Some(ended.exit),
                Recovery::Tenure(_) => None,
                Recovery::Waits => panic!("a restart role waits"),
            };
            let issued = crate::host::fencer_tests::commands(&left.registry).len() - commands;
            (exit, issued)
        };
        match lands {
            Lands::BeforeTheBump => {
                assert!(
                    matches!(released.borrow()[..], [Outcome::Committed(_)]),
                    "the parked transfer committed: {:?}",
                    released.borrow()
                );
                let Recovery::Ended(ended) = recovery else {
                    panic!("the bump over the transferred record acquired a tenure");
                };
                assert!(
                    matches!(ended.exit, Exit::Held { .. }),
                    "the refused bump holds: {:?}",
                    ended.exit
                );
                assert_eq!(issued, ["report"], "no command after Report #1");
                drop(ended);
                let handed = record_of(&store);
                assert_eq!(
                    (handed.owner, handed.standby, handed.attempts),
                    (c, None, before.attempts + 2)
                );
                standby_serves(&left).unwrap_or_else(|failure| panic!("{failure}"));
                assert_eq!(record_of(&store).owner, c);
                let (exit, issued) = restart_of(owner);
                assert_eq!(
                    (exit, issued),
                    (Some(Exit::Deposed), 0),
                    "the outgoing owner reads itself deposed"
                );
            }
            Lands::AfterTheBump => {
                assert!(
                    matches!(
                        released.borrow()[..],
                        [Outcome::NotCommitted(Refusal::Condition)]
                    ),
                    "the parked transfer lost its condition: {:?}",
                    released.borrow()
                );
                let Recovery::Tenure(tenure) = recovery else {
                    panic!("the outgoing owner's restart acquired no tenure");
                };
                drop(tenure);
                let bumped = record_of(&store);
                assert_eq!(
                    (bumped.owner, bumped.standby, bumped.attempts),
                    (before.owner, before.standby, before.attempts + 2)
                );
                let (exit, issued) = restart_of(Identity::standby());
                assert_eq!(
                    (exit, issued),
                    (Some(Exit::Deposed), 0),
                    "the target reads another owner and issues no command"
                );
                let mut held = warm_objects();
                let (mut choices, mut reached) = (Choices::of(2), Reached::default());
                crate::host::serve::tests::inline(|| {
                    cycle(left.volume.clone(), &mut held, &mut choices, &mut reached)
                })
                .unwrap_or_else(|failure| panic!("the owner's tenure: {failure}"));
                assert_eq!(record_of(&store).owner, before.owner);
            }
        }
    }
}

/// The warm object the held-INVALIDATE history invalidates.
const INVALIDATED: u8 = 3;

/// The entry of [`INVALIDATED`]'s INVALIDATE: its key over the interval of version 0, the version of every warm
/// object.
fn held_entry() -> crate::storage::page_coverage::Entry {
    use crate::storage::CacheVersion;
    use crate::storage::page_coverage::Interval;
    let key = crate::storage::warm_sim::object_key(INVALIDATED);
    (
        key,
        Interval::new(CacheVersion(0), CacheVersion(0)).unwrap(),
    )
}

/// The warm objects without [`INVALIDATED`]: what a successor serves once the INVALIDATE's object is excluded.
fn warm_after_the_invalidate() -> super::step_tests::Held {
    let mut objects = super::step_tests::warm_objects();
    objects.remove(&INVALIDATED);
    objects
}

/// What the outgoing tenure of the held-INVALIDATE history left, with its readings as plain values.
struct HeldAtStop {
    volume: Volume,
    registry: crate::storage::gate_fixture::Control,
    exit: Exit,
    /// The proof of the owner's shutdown: `AllReturned` once every command its volume accepted returned, and `None`
    /// when the owner did not shut down.
    returned: Option<crate::storage::Quiesced>,
    /// Why the exit resumed in place, when it did; the tenure then transferred nothing.
    resumed: Option<crate::failover::report::Resume>,
    /// Whether the admission of the INVALIDATE returned the removal of a resident object, or its refusal; `None`
    /// when no turn of the fills-stopped stage found the drain's capture pass under way.
    removed: Option<Result<bool, crate::storage::InvalidateError>>,
    /// The held INVALIDATEs before and after the turn that stopped mutations, then the requests the store received
    /// for the entry's page from the start of that turn, its own coverage step included, to the tenure's end.
    stop: Option<(usize, usize, usize)>,
    /// Whether a turn acknowledged the entry.
    acknowledged: bool,
    /// From the admission to the tenure's end: whether the store received a write of the entry's page, the commits
    /// the page gained, and whether the stored page covers the entry at that end.
    page: (bool, usize, bool),
    /// The record the store holds after the tenure.
    record: ShardRecord,
    /// The checkpoint the record named at the end of the turn that stopped mutations, which the drain's Publish
    /// wrote, with the record's cut on that turn.
    published: Option<(crate::failover::records::NamedCheckpoint, u64)>,
    /// The tenure's session.
    session: u64,
    /// The durable end of the tenure's suffix log, sampled on the first turn after which the owner reports a state
    /// other than `Serving`: `Some` only with the log idle and its head equal to its durable end.
    durable: Option<u64>,
}

/// The unknown replies [`held_at_the_stop`] arms for the page writes behind the entry's first: more writes than a
/// drain issues, a view period or more apart, before it stops mutations.
const LATER_PAGE_WRITES: usize = 8;

/// The outgoing tenure of the held-INVALIDATE history: the owner's tenure of the warm volume, with the standby
/// holding no registration and the stage's store behind [`Paged`](super::cover_tests::Paged), receives one transfer
/// request once its duties are open. On the first turn of the fills-stopped stage that finds the drain's capture
/// pass under way it admits the INVALIDATE of [`held_entry`]: the pass started on an earlier turn, so its cut holds
/// the object and the removal's record lies at or above that cut. The entry's first page write meets an unknown
/// reply and applies when `committed`; each later page write meets an unknown reply and applies nothing, so the
/// entry stays held until the drain stops mutations. A tenure whose exit resumes in place ends at the next round.
fn held_at_the_stop(committed: bool) -> HeldAtStop {
    use super::cover_tests::{On, Paged, commits, pages, stored_covers};
    use super::step_tests::{NEVER, STEP_US, step_duties_on};
    use crate::failover::serving::State;
    use crate::net::DrainStage;
    use crate::storage::page_coverage::page_of;
    use crate::storage::store::sim::Arm;
    use crate::storage::{InvalidateError, WorkBudget};
    super::roll_tests::reset();
    let entry = held_entry();
    crate::host::serve::loop_tests::staged_over_on(
        warm(),
        own_alone(),
        || crate::storage::warm_sim::storage(1),
        |mut stage| {
            let probe = Paged::over(&stage.store);
            let policy = Some(super::capture_tests::policy_every(NEVER));
            let mut duties = step_duties_on(&stage, probe.clone(), policy, STEP_US)
                .requesting(key(), super::roll_tests::deadline());
            let (storage, store) = (stage.storage, stage.store.clone());
            let session = (stage.owner.as_ref().expect("a live owner")).tenure().get();
            let mut requested = false;
            // The admission's answer, the entry's page, and the page's logged requests and its commits then.
            let mut admitted = None::<(Result<bool, InvalidateError>, u16, usize, usize)>;
            let (mut stopped, mut acknowledged) = (None, false);
            let (mut published, mut withdrawn, mut durable) = (None, false, None);
            let (served, _) = stage.serve_until(
                |_, _, stop| {
                    let resumed = super::roll_tests::resumed_reason().is_some();
                    stop.store(resumed, std::sync::atomic::Ordering::Release);
                },
                |owner, now| {
                    crate::storage::owner_fixture::set_clock(
                        storage,
                        &[Some(super::capture::nanos(now))],
                    );
                    if !requested
                        && duties.open() == super::Open::Opened
                        && let Some(read) = duties.read.as_ref()
                    {
                        duties.deliver(&transfer_request(read.value()));
                        requested = true;
                    }
                    let stage_before = owner.draining();
                    if admitted.is_none()
                        && stage_before == Some(DrainStage::Fills)
                        && !pass_idle(&duties)
                    {
                        let page = page_of(&entry.0, pages(owner));
                        probe.fault(On::PageWrite, Arm::Timeout { commit: committed });
                        for _ in 0..LATER_PAGE_WRITES {
                            probe.fault(On::PageWrite, Arm::Timeout { commit: false });
                        }
                        let mut budget = WorkBudget::new(1 << 20);
                        let removed = owner
                            .invalidate_interval(&entry.0, entry.1, 4, &mut budget)
                            .map(|removal| {
                                removal.is_some_and(|removal| removal.removed.is_some())
                            });
                        let (asked, at) = (probe.on(page).len(), commits(&store, page));
                        admitted = Some((removed, page, asked, at));
                    }
                    let held_before = owner.held_invalidations();
                    let asked_before = admitted.map_or(0, |(_, page, ..)| probe.on(page).len());
                    let exit = duties.turn(owner, now);
                    acknowledged |= duties.acknowledged().contains(&entry);
                    if stage_before == Some(DrainStage::Fills)
                        && owner.draining() == Some(DrainStage::Mutations)
                    {
                        stopped = Some((held_before, owner.held_invalidations(), asked_before));
                        let record = record_of(&store);
                        published = record.checkpoint.map(|named| (named, record.cut));
                    }
                    if !withdrawn && owner.authority_report().state != State::Serving {
                        withdrawn = true;
                        durable = super::step_tests::settled_end(storage);
                    }
                    exit
                },
            );
            let (page, stop) = match admitted {
                Some((_, page, asked, at)) => {
                    let log = probe.on(page);
                    let written = log[asked..].contains(&true);
                    let covered = stored_covers(&store, page, entry);
                    (
                        (written, commits(&store, page) - at, covered),
                        stopped.map(|(before, after, from)| (before, after, log.len() - from)),
                    )
                }
                None => ((false, 0, false), None),
            };
            HeldAtStop {
                volume: (stage.store.clone(), stage.media.clone()),
                registry: stage.registry.clone(),
                exit: served.exit,
                returned: (served.teardown.as_ref().ok()).map(|shutdown| shutdown.proof),
                resumed: super::roll_tests::resumed_reason(),
                removed: admitted.map(|(removed, ..)| removed),
                stop,
                acknowledged,
                page,
                record: record_of(&stage.store),
                published,
                session,
                durable,
            }
        },
    )
}

/// What the successor of the held-INVALIDATE history served and read.
struct Succeeded {
    /// The answers to the GETs of the seeded cycles' keys, 1 to 12 in order, as far as the tenure got.
    served: Vec<(u8, crate::net::Outcome, Vec<u8>)>,
    exit: Exit,
    /// The checkpoint named by the shard record read that the standby's restart accepted, which its warm load reads
    /// from, with that record's cut; `None` when the owner keeps no such read or its record names no checkpoint.
    checkpoint: Option<(crate::failover::records::NamedCheckpoint, u64)>,
    /// The simulated device's capture from the successor's restart to `Live`, read at the stage's entry: the layout
    /// the warm load read under, whether the capture overflowed, and the prefix units that its read commands
    /// overlapping the layout's checkpoint-slot area touch, each once, ascending, those outside the area included;
    /// `None` for an attach that began no warm read.
    slot_reads: Option<(crate::failover::records::Layout, bool, Vec<u64>)>,
    /// The successor's recovery report, whose warm part counts the load's failed and unread slot units and the
    /// entries it installed and omitted.
    recovery: crate::storage::RecoveryReport,
}

/// The prefix units that the read commands captured in `capture` touch where a read overlaps the area of `layout`'s
/// checkpoint slots, each once, ascending. A read that overlaps the area reports every unit it touches, those ahead
/// of the area's first unit or behind its last included, so a read that runs out of the area shows; a read that
/// lies wholly outside the area reports none.
fn slot_units_read(
    capture: &crate::storage::device::sim::Capture,
    layout: &crate::failover::records::Layout,
) -> Vec<u64> {
    use crate::failover::records::FIRST_SLOT_UNIT;
    use crate::storage::device::Operation;
    use crate::storage::device::sim::Captured;
    let unit = crate::storage::IO_UNIT as u64;
    let slots = u64::from(layout.slots) * u64::from(layout.slot_units);
    let area = FIRST_SLOT_UNIT..FIRST_SLOT_UNIT + slots;
    let read = |event: &Captured| match *event {
        Captured::Submitted {
            operation: Operation::Read,
            device,
            ..
        } => Some(device.start() / unit..device.end().div_ceil(unit)),
        _ => None,
    };
    let mut units: Vec<u64> = (capture.events.iter())
        .filter_map(read)
        .filter(|read| read.start < area.end && area.start < read.end)
        .flatten()
        .collect();
    units.sort_unstable();
    units.dedup();
    units
}

/// The successor of the held-INVALIDATE history: the standby's restart and warm load over the volume and the
/// reservation table `left` holds, with the replay's exclusion as production runs it or, without `excluding`, under
/// the replay's plant `NoExclusion`, set around the tenure, whose load alone replays. The tenure is sent one GET of
/// each of the seeded cycles' keys, in order, and ends once the last is answered; one that ends earlier leaves the
/// answers it gave. It issues no FILL and no INVALIDATE.
fn succeeded(left: &HeldAtStop, excluding: bool) -> Succeeded {
    use super::capture_tests::GetRun;
    use super::step_tests::{KEYS, NEVER, step_duties_for};
    use crate::storage::{DELTA_REPLAY_PLANT, DeltaReplayPlant};
    let identity = crate::host::recover_tests::Identity::standby();
    let plant = (!excluding).then_some(DeltaReplayPlant::NoExclusion);
    let volume = (left.volume.clone(), left.registry.clone());
    let keys: Vec<u8> = KEYS.collect();
    let tenure = |mut stage: crate::host::serve::loop_tests::Stage<'_>| {
        let recovery = stage.owner.as_ref().map(|owner| owner.recovery_report());
        let accepted = (stage.owner.as_mut()).and_then(crate::host::serve::named_read);
        let checkpoint = accepted.and_then(|read| {
            let record = read.value();
            record.checkpoint.map(|named| (named, record.cut))
        });
        let capture = stage.rounds.control.capture();
        let layout = (stage.owner.as_ref()).and_then(|owner| owner.warm_layout());
        let slot_reads =
            layout.map(|layout| (layout, capture.overflow, slot_units_read(&capture, &layout)));
        let policy = Some(super::capture_tests::policy_every(NEVER));
        let mut duties = step_duties_for(&stage, policy, identity.host);
        let mut gets = GetRun::new(&keys);
        let (served, _) = stage.serve_until(
            |rounds, _, stop| {
                if gets.turn(rounds) {
                    stop.store(true, std::sync::atomic::Ordering::Release);
                }
            },
            |owner, now| duties.turn(owner, now),
        );
        Succeeded {
            served: gets.done,
            exit: served.exit,
            checkpoint,
            slot_reads,
            recovery: recovery.expect("a live successor"),
        }
    };
    with_cell(&DELTA_REPLAY_PLANT, plant, || {
        crate::host::serve::loop_tests::staged_restart_as(identity, volume, tenure)
    })
}

/// A reading of a held-INVALIDATE cell, judged after the successor's serve passed: `Err` names the premise, what
/// the cell read and what the premise wants.
fn premise<T: PartialEq + std::fmt::Debug>(name: &str, read: T, wanted: T) -> Result<(), String> {
    match read == wanted {
        true => Ok(()),
        false => Err(format!(
            "the successor served the expected set; premise unmet, {name}: read {read:?}, wanted {wanted:?}"
        )),
    }
}

/// One cell of the held-INVALIDATE history, driven by one thread with the recovery helpers inline, each tenure's
/// warm load joining the scoped workers of its shares that hold work before it goes on: the outgoing tenure of
/// [`held_at_the_stop`], whose coverage write applied when `committed`, then the successor of [`succeeded`], with
/// the replay's exclusion as production runs it when `excluding`. The successor's serve is judged first, key by key
/// against `expected` as the seeded cycles judge theirs, and the readings of both tenures after it, so a break in
/// what the successor serves fails by that serve. Three failures stand around the serve: an outgoing tenure whose
/// record does not name the standby owner landed no transfer and runs no successor, one that admitted no INVALIDATE
/// held none and runs no successor, and a successor that ended before every GET was answered fails by the count of
/// its answers once those it gave were judged. `Err` holds the first failure, and `Ok` the successor's answers once
/// the serve and every reading passed, for a caller that judges the same answers against another expected set.
fn held_invalidate_cell(
    committed: bool,
    excluding: bool,
    expected: &super::step_tests::Held,
) -> Result<Vec<(u8, crate::net::Outcome, Vec<u8>)>, String> {
    let standby = crate::failover::takeover::tests::c_host();
    let (left, after) = crate::host::serve::tests::inline(|| {
        let left = held_at_the_stop(committed);
        // Only a record that names the standby owner gives the standby's restart a tenure.
        if left.record.owner != standby {
            let (exit, resumed, owner) = (&left.exit, left.resumed, left.record.owner);
            return Err(format!(
                "no transfer landed: the outgoing tenure ended {exit:?}, its exit resumed {resumed:?} and the \
                 record names {owner:?} owner"
            ));
        }
        // With no INVALIDATE admitted the key's object stays resident, so a served key would show no excluder.
        if !matches!(left.removed, Some(Ok(_))) {
            let removed = left.removed;
            return Err(format!(
                "no INVALIDATE was admitted: the admission read {removed:?}, the owner's refusal, or None where no \
                 turn of the fills-stopped stage found the drain's capture pass under way"
            ));
        }
        let after = succeeded(&left, excluding);
        Ok((left, after))
    })?;
    let (answered, asked) = (after.served.len(), super::step_tests::KEYS.count());
    (after.served.iter().cloned()).try_for_each(|get| super::step_tests::judged(expected, get))?;
    if answered != asked {
        let exit = after.exit;
        return Err(format!(
            "the successor ended {exit:?} with {answered} of {asked} GETs answered"
        ));
    }
    premise(
        "the outgoing tenure stopped with every command its volume accepted returned",
        (left.exit, left.returned),
        (Exit::Stopped, Some(crate::storage::Quiesced::AllReturned)),
    )?;
    premise(
        "the admission, after the drain's pass started, returned a removal",
        left.removed,
        Some(Ok(true)),
    )?;
    premise(
        "the held INVALIDATEs before and after the turn that stopped mutations, the requests for the entry's page \
         from the start of that turn to the tenure's end, and whether a turn acknowledged the entry",
        (left.stop, left.acknowledged),
        (Some((1, 0, 0)), false),
    )?;
    premise(
        "a page write was issued, and committed and covers the entry in the committed arm alone",
        left.page,
        (true, usize::from(committed), committed),
    )?;
    let own = (left.published).filter(|(named, _)| named.session == left.session);
    let outgoing = (left.record.checkpoint).map(|named| (named, left.record.cut));
    premise(
        "the record names the checkpoint this tenure's drain published, at the cut the record held on the turn \
         that stopped mutations",
        outgoing,
        own,
    )?;
    let cut = left.record.cut;
    let certified = (left.record.ancestry.as_slice().iter())
        .find(|suffix| suffix.session == left.session)
        .map(|suffix| suffix.certified);
    premise(
        &format!(
            "the record's own-session certified end is above its cut {cut} and equals the durable end sampled on the \
             first turn after which the owner reports a state other than Serving, with the log idle and its head \
             equal to its durable end"
        ),
        (certified, certified.is_some_and(|end| end > cut)),
        (left.durable, true),
    )?;
    let warm = after.recovery.warm;
    premise(
        "the successor stopped at its script's end, its restart accepted a record that names that checkpoint at \
         that cut, and its load reports no failed and no unread unit",
        (
            after.exit,
            after.checkpoint,
            warm.failed_units,
            warm.unread_units,
        ),
        (Exit::Stopped, outgoing, 0, 0),
    )?;
    // An attach that began no warm read leaves the reading `None`, which differs from the wanted `Some`, so the
    // premise fails.
    let layout = (after.slot_reads.as_ref()).map(|(layout, ..)| layout);
    let named_units: Vec<u64> = (layout.zip(left.record.checkpoint))
        .map(|(layout, named)| {
            let units = 0..named.units;
            (units.filter_map(|unit| layout.prefix_unit(named.slot, unit))).collect()
        })
        .unwrap_or_default();
    let read = (after.slot_reads.as_ref()).map(|(_, overflow, units)| (*overflow, units.clone()));
    premise(
        "the device's capture from the successor's restart to Live did not overflow, and its reads of the checkpoint \
         slots touch the units of the checkpoint the outgoing record names and no other",
        read,
        Some((false, named_units)),
    )?;
    // With the replay's exclusion off the fenced coverage is the one excluder left, in the committed arm alone;
    // under production's replay the count is free, so the cell passes whichever excluder leaves the invalidated
    // object's stored entry out first.
    let by_coverage = |omitted: u64| (!excluding).then_some(omitted);
    premise(
        "the load installed the expected set and, with the replay's exclusion off, the fenced coverage omitted",
        (warm.installed, by_coverage(warm.omitted)),
        (expected.len() as u64, by_coverage(u64::from(committed))),
    )?;
    Ok(after.served)
}

/// `HandoffCutIsExact` for an INVALIDATE that is held for its coverage write when the drain stops mutations and is
/// never acknowledged, in four cells of one scripted history. The key's object is resident and the tenure's suffix
/// is required, so the admission removed the object and recorded the removal at or above the cut of the drain's
/// pass before the entry was held, and the stop of mutations dropped the entry, with no request for the entry's
/// page from that turn to the tenure's end.
///
/// Cells 1 and 2 run the successor's replay as production does: the successor answers missing for the key whether
/// the coverage write committed or was dropped, and serves every other warm object with its exact bytes. Cells 3
/// and 4 turn the replay's exclusion off and read the two excluders apart: with the page committed the fenced
/// coverage alone keeps the object out, and with it dropped nothing does, so the successor serves the key's earlier
/// version, the object the INVALIDATE removed, with its exact bytes. The dropped-page control suppresses the effect
/// of the decoded removal on the successor's exclusion set; it does not suppress the removal record on the medium.
/// What the successor serves where neither the fenced coverage nor the replay excludes the key is observed in cell 4
/// and nowhere in production's run of this history.
#[test]
fn a_successor_answers_missing_for_an_invalidate_held_at_the_stop_of_mutations_by_each_excluder_alone()
 {
    let (missing, earlier) = (
        warm_after_the_invalidate(),
        super::step_tests::warm_objects(),
    );
    let cells = [
        (1, true, true, &missing),
        (2, false, true, &missing),
        (3, true, false, &missing),
        (4, false, false, &earlier),
    ];
    let failures: Vec<String> = (cells.into_iter())
        .filter_map(|(cell, committed, excluding, expected)| {
            let failed = held_invalidate_cell(committed, excluding, expected).err()?;
            Some(format!(
                "cell {cell}, the coverage write committed {committed}, the replay excludes {excluding}: {failed}"
            ))
        })
        .collect();
    assert!(failures.is_empty(), "{failures:#?}");
}

/// Control for the cells' judge of the successor's serve, over one run of the dropped arm with the replay's
/// exclusion off. The run is first judged as cell 4 and must hold, its answers matching the full warm set and all
/// its cell premises passing, so it is the dropped arm the control names: an INVALIDATE admitted, held and dropped
/// at the stop of mutations, a page write issued and not committed, and a load that read the named checkpoint alone.
/// The same answers, given in order to the same judge with the key expected missing, as the dropped arm under
/// production's replay is judged, then fail by the successor's serve of the key. The failure names the object, the
/// bytes served, which are the earlier version's, and the absent expectation.
#[test]
fn control_a_dropped_coverage_write_with_the_replay_s_exclusion_off_serves_the_earlier_version() {
    let answers = held_invalidate_cell(false, false, &super::step_tests::warm_objects())
        .expect("the dropped arm with the replay's exclusion off holds in full");
    let missing = warm_after_the_invalidate();
    let failure = (answers.into_iter())
        .try_for_each(|get| super::step_tests::judged(&missing, get))
        .expect_err("the successor served the invalidated key's earlier version");
    let earlier = super::capture_tests::replaced(INVALIDATED);
    assert_eq!(
        failure,
        format!("object {INVALIDATED}: served Some({earlier:?}), held None")
    );
}

/// The cells' judge takes an answer of missing only where it surfaced no byte. The cells get their answers from the
/// client, which ends a request that handed out bytes as incomplete and not as missing, so no cell feeds the judge
/// this answer: for a key the expected set holds no object for, an answer of missing with no byte passes, and one
/// that surfaced two bytes fails by the object and the count of those bytes.
#[test]
fn an_answer_of_missing_that_surfaced_bytes_fails_the_judge_by_the_count_of_its_bytes() {
    use crate::net::Outcome;
    let expected = warm_after_the_invalidate();
    let judged =
        |bytes| super::step_tests::judged(&expected, (INVALIDATED, Outcome::Missing, bytes));
    assert_eq!(judged(Vec::new()), Ok(()));
    assert_eq!(
        judged(vec![INVALIDATED, 0]),
        Err(format!(
            "object {INVALIDATED}: answered missing after 2 bytes"
        ))
    );
}

/// The successor's slot reading keeps a read that overlaps the checkpoint-slot area whole, at either edge. A read
/// that starts one unit ahead of the area's first unit and runs into it, and a read that starts on the area's last
/// unit and runs one unit past it, each report both of their units, so a load that read ahead of the slots or behind
/// them shows in the reading; a read that lies wholly ahead of the area, one wholly behind it and a write inside it
/// report nothing.
#[test]
fn a_slot_read_that_runs_out_of_the_slot_area_at_either_edge_reports_every_unit_it_touches() {
    use crate::failover::records::FIRST_SLOT_UNIT;
    use crate::storage::device::sim::{Capture, Captured};
    use crate::storage::device::{CommandToken, DeviceRange, Operation};
    let layout = crate::storage::warm_sim::layout();
    let unit = crate::storage::IO_UNIT as u64;
    let end = FIRST_SLOT_UNIT + u64::from(layout.slots) * u64::from(layout.slot_units);
    let submitted = |ordinal, operation, first: u64, units: u32| Captured::Submitted {
        token: CommandToken::from_raw(ordinal),
        operation,
        device: DeviceRange::new(first * unit, units * unit as u32)
            .expect("a range of whole units"),
        host: 0,
        ordinal,
    };
    let capture = Capture {
        events: vec![
            submitted(0, Operation::Read, end - 1, 2),
            submitted(1, Operation::Read, end + 1, 1),
            submitted(2, Operation::Write, end - 2, 1),
            submitted(3, Operation::Read, FIRST_SLOT_UNIT - 1, 2),
            submitted(4, Operation::Read, FIRST_SLOT_UNIT - 2, 1),
        ],
        overflow: false,
        accepted: 5,
    };
    assert_eq!(
        slot_units_read(&capture, &layout),
        [FIRST_SLOT_UNIT - 1, FIRST_SLOT_UNIT, end - 1, end]
    );
}

/// The record a transfer request was sealed for and the last status its tenure published, where a no-holder hold
/// withdrew the tenure while the request was pending. The tenure is a linked one of the warm volume, with a
/// capture policy, a roll cap and the request intake, that publishes on every turn and takes no client request. On
/// the turn its open settles, every registrant of the reservation table stops holding, the inline lane starts to
/// hold its completions and the request is delivered, so the request reads `received` when a Report of the
/// authority finds nobody holding and withdraws the tenure for `Cause::Unheld`. The lane lets its completions go
/// from the first turn that finds the authority withdrawn, so the owner observes the shard record again. The
/// tenure is stopped on the first status whose entry reads the request `waiting`, or at round `CAP`.
pub(crate) fn pending_at_a_no_holder_hold() -> (ShardRecord, crate::host::link::Status) {
    use super::step_tests::{NEVER, step_duties};
    use crate::failover::report::ExitStatus;
    use crate::failover::serving::State;
    const CAP: u64 = 3_000;
    let registry = own_alone();
    crate::host::serve::loop_tests::staged_over_on(
        warm(),
        registry.clone(),
        || crate::storage::warm_sim::storage(1),
        |mut stage| {
            let link = &crate::host::link::Link::default();
            let policy = Some(super::capture_tests::policy_every(NEVER));
            let mut duties = step_duties(&stage, policy)
                .rolling(super::roll_tests::deadline(), 0)
                .requesting(key(), super::roll_tests::deadline())
                .linked(super::Linked {
                    link,
                    run: crate::host::link::tests::run(7),
                    status_us: 1,
                    recovery: Some(crate::failover::report::RecoveryStatus::NO_ATTEMPT),
                    ended: None,
                });
            let storage = stage.storage;
            let (mut sealed_for, mut last) = (None, None);
            stage.serve_until(
                |_, round, stop| {
                    if round >= CAP {
                        stop.store(true, std::sync::atomic::Ordering::Release);
                    }
                },
                |owner, now| {
                    crate::storage::owner_fixture::set_clock(
                        storage,
                        &[Some(super::capture::nanos(now))],
                    );
                    if duties.open() == super::Open::Opened
                        && sealed_for.is_none()
                        && let Some(record) = duties.read.as_ref().map(|read| *read.value())
                    {
                        for entry in &mut registry.borrow_mut().entries {
                            entry.holder = false;
                        }
                        duties.lane.inline_mut().hold();
                        duties.deliver(&transfer_request(&record));
                        sealed_for = Some(record);
                    }
                    let state = owner.authority_state();
                    if matches!(state, State::Withdrawn | State::Closed) {
                        duties.lane.inline_mut().release_all();
                    }
                    let exit = duties.turn(owner, now);
                    let published = link.status.take();
                    let request = published.and_then(|status| status.entry?.exit);
                    let waiting = request.is_some_and(|exit| exit.status == ExitStatus::Waiting);
                    last = published.or(last);
                    exit.or(waiting.then_some(Exit::Stopped))
                },
            );
            let record = sealed_for.expect("the tenure's open settles");
            (record, last.expect("the tenure publishes a status"))
        },
    )
}

/// The record a transfer request was sealed for and the first status its tenure published with the request's exit
/// `withdrawn`, where the tenure withdraws for the plan and the store commits its transfer: the last status reads
/// `exited`.
pub(crate) fn withdrawn_for_a_planned_transfer() -> (ShardRecord, crate::host::link::Status) {
    use crate::failover::report::ExitStatus;
    // `Request` is a plain `fn`, so the record leaves it through this cell.
    thread_local! {
        static SEALED_FOR: Cell<Option<ShardRecord>> = const { Cell::new(None) };
    }
    let request = |record: &ShardRecord| {
        SEALED_FOR.set(Some(*record));
        transfer_request(record)
    };
    let run = || published_statuses(request, Answer::Commit);
    let statuses = crate::host::serve::tests::inline(run);
    let record = SEALED_FOR.take().expect("the harness seals the request");
    let label = |status: &crate::host::link::Status| {
        let exit = status.entry.and_then(|entry| entry.exit);
        exit.map(|exit| exit.status)
    };
    assert_eq!(
        statuses.last().and_then(label),
        Some(ExitStatus::Exited),
        "the tenure's transfer commits"
    );
    let mut statuses = statuses.into_iter();
    let withdrawn = statuses.find(|status| label(status) == Some(ExitStatus::Withdrawn));
    (record, withdrawn.expect("a withdrawn status"))
}

fn later_restart_request(record: &ShardRecord) -> Vec<u8> {
    sealed(record, Kind::Restart, 2)
}

/// ONE-OPERATION at the driver for two operations that bind one tenure, as a wave's abandoned action and the
/// action admitted behind it do. The first to arrive is accepted and runs to its exit. The other arrives while the
/// first is the running operation and starts no machine: a later sequence binds `Busy`, an earlier one
/// `LowSequence`.
#[test]
fn of_two_operations_bound_to_one_tenure_the_first_to_arrive_runs_and_the_other_starts_nothing() {
    let planned = || Exit::Rerun(crate::host::Rerun::Planned);
    let rows: [(Request, u8, Binding, Exit); 3] = [
        (restart_request, 2, Binding::Busy, planned()),
        (later_restart_request, 1, Binding::LowSequence, planned()),
        (transfer_request, 2, Binding::Busy, Exit::Stopped),
    ];
    for (first, other, refusal, ending) in rows {
        bindings();
        let mut sent = false;
        let left = requested_with(
            (warm(), first, at_open),
            Answer::Commit,
            Built::BOTH,
            super::roll_tests::deadline(),
            |_| {},
            |slot| {
                let taken = BOUND.with(|cell| !cell.borrow().is_empty());
                if taken && !sent {
                    let duties = slot.as_mut().unwrap();
                    let record = *duties.read.as_ref().unwrap().value();
                    duties.deliver(&sealed(&record, Kind::Restart, other));
                    sent = true;
                }
            },
        );
        assert!(sent, "{other}: the second request went out");
        assert_eq!(bindings(), [Binding::Accept, refusal], "{other}");
        assert_eq!(super::roll_tests::starts(), 1, "{other}: one machine");
        assert_eq!(left.exit, ending, "{other}");
    }
}

fn transfer_to_no_standby(record: &ShardRecord) -> Vec<u8> {
    let other = crate::failover::takeover::tests::b_host();
    assert_ne!(record.standby, Some(other));
    sealed(record, Kind::Transfer { target: other }, 2)
}

/// ONE-OPERATION for a copy sealed before a later request of its tenure. The later request is a transfer toward a
/// host the record does not name standby: the ledger accepts it, its first view fails the REQUEST-START check, and
/// it resumes `standby` with no drain stage. A restart sealed at an earlier sequence then binds `LowSequence`
/// while the transfer is the running operation and again behind its resume, and starts no machine. The same
/// restart delivered alone is accepted and restarts the tenure
/// (`an_accepted_restart_request_restarts_once_with_owner_and_standby_unchanged`).
#[test]
fn a_later_request_that_resumes_before_any_drain_spends_an_earlier_sealed_copy() {
    use crate::failover::report::{ExitStatus, Resume};
    bindings();
    let mut sent = 0;
    let left = requested_with(
        (warm(), transfer_to_no_standby, at_open),
        Answer::Commit,
        Built::BOTH,
        super::roll_tests::deadline(),
        |_| {},
        |slot| {
            let taken = BOUND.with(|cell| !cell.borrow().is_empty());
            let resumed = super::roll_tests::resumed_reason().is_some();
            if (taken && sent == 0) || (resumed && sent == 1) {
                let duties = slot.as_mut().unwrap();
                let record = *duties.read.as_ref().unwrap().value();
                duties.deliver(&sealed(&record, Kind::Restart, 1));
                sent += 1;
            }
        },
    );
    assert_eq!(
        sent, 2,
        "one copy beside the running transfer and one behind its resume"
    );
    assert_eq!(
        bindings(),
        [Binding::Accept, Binding::LowSequence, Binding::LowSequence]
    );
    assert_eq!(
        super::roll_tests::starts(),
        1,
        "the transfer's machine alone"
    );
    assert!(!left.drained && left.admission_open);
    assert_eq!(left.exit, Exit::Stopped, "the tenure served to the stop");
    assert_eq!(left.status, Some(ExitStatus::Resumed(Resume::Standby)));
}

/// The exits the owner's report entry showed since the last read, each as the first byte of its operation and its
/// status; the read clears them.
fn marks() -> Vec<(u8, crate::failover::report::ExitStatus)> {
    let shown = MARKS.with(|marks| std::mem::take(&mut *marks.borrow_mut()));
    (shown.iter())
        .map(|exit| (exit.operation.bytes()[0], exit.status))
        .collect()
}

/// A request of `kind` under operation `[operation; 16]` at sequence `(1, counter)` with its own deadline.
fn request_at(
    record: &ShardRecord,
    kind: Kind,
    operation: u8,
    counter: u32,
    deadline_us: u32,
) -> Vec<u8> {
    let request = PlannedRequest {
        kind,
        operation: ExitOperation::new([operation; 16]).unwrap(),
        sequence: Sequence::of(1, counter),
        shard: record.shard,
        generation: record.generation,
        attempts: record.attempts,
        owner: record.owner,
        deadline_us: NonZeroU32::new(deadline_us).unwrap(),
    };
    encode(&request, &key()).to_vec()
}

/// Operation 2 at sequence 2: a restart whose own deadline is 1 microsecond.
fn short_restart(record: &ShardRecord) -> Vec<u8> {
    request_at(record, Kind::Restart, 2, 2, 1)
}

/// Operation 2 at sequence 4, sealed behind a request at sequence 3.
fn short_restart_at_four(record: &ShardRecord) -> Vec<u8> {
    request_at(record, Kind::Restart, 2, 4, 1)
}

/// Operation 2 at sequence 2: a transfer toward the owner itself, whose own deadline is 1 microsecond.
fn short_transfer_to_the_owner(record: &ShardRecord) -> Vec<u8> {
    let target = record.owner;
    request_at(record, Kind::Transfer { target }, 2, 2, 1)
}

/// Operation 5 at sequence 5: a restart with the longest deadline.
fn wanted_restart(record: &ShardRecord) -> Vec<u8> {
    request_at(record, Kind::Restart, 5, 5, u32::MAX)
}

/// A restart whose own deadline is 1 microsecond, on a tenure whose clock advances between its receipt and its
/// first view: the ledger accepts it, the deadline ends it before a machine starts, and no drain stage is entered.
/// The entry names its operation `received` for the turn of the receipt and `resumed-deadline` from the next turn.
/// A restart sealed at an earlier sequence then binds `LowSequence`, and a second copy of the short restart binds
/// `Repeat` under its own sequence and under a later one.
#[test]
fn a_restart_with_a_one_microsecond_deadline_ends_before_any_drain_and_spends_each_earlier_copy() {
    use crate::failover::report::{ExitStatus, Resume};
    let before = record_of(&warm().0);
    bindings();
    marks();
    let mut sent = false;
    let left = requested_with(
        (warm(), short_restart, at_open),
        Answer::Commit,
        Built::BOTH,
        super::roll_tests::deadline(),
        |_| {},
        |slot| {
            if !sent && super::roll_tests::resumed_reason().is_some() {
                let duties = slot.as_mut().unwrap();
                let record = *duties.read.as_ref().unwrap().value();
                duties.deliver(&request_at(&record, Kind::Restart, 1, 1, u32::MAX));
                duties.deliver(&short_restart(&record));
                duties.deliver(&request_at(&record, Kind::Restart, 2, 3, 1));
                sent = true;
            }
        },
    );
    assert!(sent, "the short restart resumed");
    assert_eq!(
        bindings(),
        [
            Binding::Accept,
            Binding::LowSequence,
            Binding::Repeat,
            Binding::Repeat
        ]
    );
    assert_eq!(super::roll_tests::starts(), 0, "no machine started");
    assert!(!left.drained && left.admission_open);
    assert_eq!(left.exit, Exit::Stopped, "the tenure served to the stop");
    assert_eq!(
        marks(),
        [
            (2, ExitStatus::Received),
            (2, ExitStatus::Resumed(Resume::Deadline))
        ]
    );
    assert_eq!(left.record.attempts, before.attempts + 1, "no E consumed");
}

/// A short restart that meets a running operation or a running roll binds `Busy`, and the entry shows no exit of
/// its operation. A requested restart beside it ends in its own restart, and a roll in its own. Where the
/// requested restart resumes in place, the same copy of the short restart then binds `LowSequence`, and the short
/// restart under a later sequence is accepted and reads `resumed-deadline`.
#[test]
fn a_short_restart_beside_a_running_exit_or_roll_binds_busy_and_leaves_no_mark() {
    use crate::failover::report::{ExitStatus, Restart, Resume};
    let planned = Exit::Rerun(crate::host::Rerun::Planned);

    bindings();
    marks();
    let mut sent = false;
    let left = requested_with(
        (warm(), restart_request, at_open),
        Answer::Commit,
        Built::BOTH,
        super::roll_tests::deadline(),
        |_| {},
        |slot| {
            let taken = BOUND.with(|cell| !cell.borrow().is_empty());
            if taken && !sent {
                let duties = slot.as_mut().unwrap();
                let record = *duties.read.as_ref().unwrap().value();
                duties.deliver(&short_restart(&record));
                sent = true;
            }
        },
    );
    assert_eq!(bindings(), [Binding::Accept, Binding::Busy]);
    assert_eq!(super::roll_tests::starts(), 1);
    assert_eq!(left.exit, planned);
    assert_eq!(
        marks(),
        [
            (1, ExitStatus::Received),
            (1, ExitStatus::Draining),
            (1, ExitStatus::Restarting(Restart::Planned))
        ],
        "the entry shows the running restart alone"
    );

    let unnamed = warm();
    crate::failover::takeover::tests::designate(&unnamed.0, None);
    bindings();
    let mut phase = 0;
    let left = requested_with(
        (unnamed, restart_request, at_open),
        Answer::Commit,
        Built::BOTH,
        super::roll_tests::deadline(),
        |_| {},
        |slot| {
            let taken = BOUND.with(|cell| !cell.borrow().is_empty());
            let resumed = super::roll_tests::resumed_reason().is_some();
            if (taken && phase == 0) || (resumed && phase == 1) {
                let duties = slot.as_mut().unwrap();
                let record = *duties.read.as_ref().unwrap().value();
                duties.deliver(&short_restart(&record));
                if phase == 1 {
                    duties.deliver(&request_at(&record, Kind::Restart, 2, 3, 1));
                }
                phase += 1;
            }
        },
    );
    assert_eq!(
        bindings(),
        [
            Binding::Accept,
            Binding::Busy,
            Binding::LowSequence,
            Binding::Accept
        ]
    );
    assert_eq!(
        super::roll_tests::starts(),
        1,
        "the requested restart's machine alone"
    );
    assert_eq!(left.exit, Exit::Stopped);
    assert_eq!(
        marks(),
        [
            (1, ExitStatus::Received),
            (1, ExitStatus::Resumed(Resume::Store)),
            (2, ExitStatus::Received),
            (2, ExitStatus::Resumed(Resume::Deadline))
        ]
    );

    bindings();
    let left = requested(
        (warm(), short_restart, |rolling| rolling),
        Answer::Commit,
        super::roll_tests::deadline(),
        |duties| duties.roll_due = true,
    );
    assert_eq!(bindings(), [Binding::Busy]);
    assert!(matches!(
        left.started,
        Some(crate::failover::planned::ExitKind::Roll { .. })
    ));
    assert_eq!(left.exit, planned);
    assert_eq!(marks(), [], "a roll and a refused request record no exit");
}

/// REQUEST-START reads the deadline against the turn's clock sample, and a 1 microsecond deadline has passed only on
/// a sample above the receipt's. With the clock held at the receipt's sample until the first view submitted behind
/// the acceptance, a short restart starts its machine and enters a drain stage. It resumes `deadline` on the next
/// higher sample, and it stays draining while the clock stands. A transfer toward the owner itself fails the
/// machine's standby check on that view under the same held clock and resumes `standby` with no drain stage, and
/// under a running clock it resumes `deadline` before its machine starts.
#[test]
fn a_short_restart_drains_when_its_first_view_reads_the_receipt_s_instant_and_a_transfer_to_the_owner_does_not()
 {
    use crate::failover::planned::ExitKind;
    use crate::failover::report::{ExitStatus, Resume};
    let run = |hold: u8, request: Request| {
        bindings();
        marks();
        let left = with_cell(&HOLD_CLOCK, hold, || {
            with_cell(&STOP_AT, Some(900), || {
                requested_with(
                    (warm(), request, at_open),
                    Answer::Commit,
                    Built::BOTH,
                    super::roll_tests::deadline(),
                    |_| {},
                    |_| {},
                )
            })
        });
        assert_eq!(bindings(), [Binding::Accept]);
        assert_eq!(left.exit, Exit::Stopped, "no run reaches a withdrawal");
        (left.started, left.drained, marks())
    };
    let received = (2, ExitStatus::Received);
    let deadline = (2, ExitStatus::Resumed(Resume::Deadline));
    let standby = (2, ExitStatus::Resumed(Resume::Standby));

    let (started, drained, shown) = run(2, short_restart);
    assert_eq!((started, drained), (Some(ExitKind::Restart), true));
    assert_eq!(
        shown,
        [received, (2, ExitStatus::Draining)],
        "the drain stands for the 900 turns of the run"
    );
    let (started, drained, shown) = run(1, short_restart);
    assert_eq!((started, drained), (Some(ExitKind::Restart), true));
    assert_eq!(shown, [received, (2, ExitStatus::Draining), deadline]);

    for hold in [2, 1] {
        let (started, drained, shown) = run(hold, short_transfer_to_the_owner);
        assert!(matches!(started, Some(ExitKind::Transfer { .. })), "{hold}");
        assert!(!drained, "{hold}");
        assert_eq!(shown, [received, standby], "{hold}");
    }
    let (started, drained, shown) = run(0, short_transfer_to_the_owner);
    assert_eq!((started, drained), (None, false));
    assert_eq!(shown, [received, deadline]);
}

/// The ledger orders by sequence alone, so a short restart ends a wanted request as it ends an abandoned one. A
/// restart sealed ahead of the short restart and delivered behind it binds `LowSequence`. One sealed behind it is
/// accepted behind it, and its `received` replaces the short restart's `resumed-deadline` in the entry on that
/// turn. Delivered ahead of it, the later-sealed restart runs and the short restart binds `LowSequence` with no
/// exit of its own in the entry.
#[test]
fn a_short_restart_spends_a_request_sealed_ahead_of_it_and_none_sealed_behind() {
    use crate::failover::report::{ExitStatus, Restart, Resume};
    let received = (2, ExitStatus::Received);
    let deadline = (2, ExitStatus::Resumed(Resume::Deadline));
    let behind = |first: Request, then: fn(&ShardRecord) -> Vec<u8>| {
        bindings();
        marks();
        let mut sent = false;
        let left = requested_with(
            (warm(), first, at_open),
            Answer::Commit,
            Built::BOTH,
            super::roll_tests::deadline(),
            |_| {},
            |slot| {
                if !sent && super::roll_tests::resumed_reason().is_some() {
                    let duties = slot.as_mut().unwrap();
                    let record = *duties.read.as_ref().unwrap().value();
                    duties.deliver(&then(&record));
                    sent = true;
                }
            },
        );
        assert!(sent);
        assert_eq!(left.exit, Exit::Stopped);
        (bindings(), marks())
    };

    let sealed_ahead = |record: &ShardRecord| request_at(record, Kind::Restart, 5, 3, u32::MAX);
    let (bound, shown) = behind(short_restart_at_four, sealed_ahead);
    assert_eq!(bound, [Binding::Accept, Binding::LowSequence]);
    assert_eq!(shown, [received, deadline]);

    let (bound, shown) = behind(short_restart, wanted_restart);
    assert_eq!(bound, [Binding::Accept, Binding::Accept]);
    assert_eq!(shown[..3], [received, deadline, (5, ExitStatus::Received)]);

    bindings();
    marks();
    let mut sent = false;
    let left = requested_with(
        (warm(), wanted_restart, at_open),
        Answer::Commit,
        Built::BOTH,
        super::roll_tests::deadline(),
        |_| {},
        |slot| {
            let taken = BOUND.with(|cell| !cell.borrow().is_empty());
            if taken && !sent {
                let duties = slot.as_mut().unwrap();
                let record = *duties.read.as_ref().unwrap().value();
                duties.deliver(&short_restart_at_four(&record));
                sent = true;
            }
        },
    );
    assert_eq!(bindings(), [Binding::Accept, Binding::LowSequence]);
    assert_eq!(left.exit, Exit::Rerun(crate::host::Rerun::Planned));
    assert_eq!(
        marks(),
        [
            (5, ExitStatus::Received),
            (5, ExitStatus::Draining),
            (5, ExitStatus::Restarting(Restart::Planned))
        ]
    );
}

/// The rows of the short restart for a transfer toward the owner itself, under a running clock. Alone it is
/// accepted and reads `resumed-deadline` with no machine and no drain stage; a restart sealed ahead of it then
/// binds `LowSequence`, a second copy of it `Repeat`, and a restart sealed behind it is accepted and replaces its
/// mark. Beside a running requested restart it binds `Busy`, and the entry shows that restart alone.
#[test]
fn a_short_transfer_to_the_owner_spends_each_earlier_copy_and_binds_busy_beside_a_running_exit() {
    use crate::failover::report::{ExitStatus, Restart, Resume};
    bindings();
    marks();
    let mut sent = false;
    let left = requested_with(
        (warm(), short_transfer_to_the_owner, at_open),
        Answer::Commit,
        Built::BOTH,
        super::roll_tests::deadline(),
        |_| {},
        |slot| {
            if !sent && super::roll_tests::resumed_reason().is_some() {
                let duties = slot.as_mut().unwrap();
                let record = *duties.read.as_ref().unwrap().value();
                duties.deliver(&request_at(&record, Kind::Restart, 1, 1, u32::MAX));
                duties.deliver(&short_transfer_to_the_owner(&record));
                duties.deliver(&wanted_restart(&record));
                sent = true;
            }
        },
    );
    assert!(sent, "the short transfer resumed");
    assert_eq!(
        bindings(),
        [
            Binding::Accept,
            Binding::LowSequence,
            Binding::Repeat,
            Binding::Accept
        ]
    );
    assert_eq!(left.exit, Exit::Stopped);
    assert_eq!(
        marks()[..3],
        [
            (2, ExitStatus::Received),
            (2, ExitStatus::Resumed(Resume::Deadline)),
            (5, ExitStatus::Received)
        ]
    );

    bindings();
    let mut sent = false;
    let left = requested_with(
        (warm(), restart_request, at_open),
        Answer::Commit,
        Built::BOTH,
        super::roll_tests::deadline(),
        |_| {},
        |slot| {
            let taken = BOUND.with(|cell| !cell.borrow().is_empty());
            if taken && !sent {
                let duties = slot.as_mut().unwrap();
                let record = *duties.read.as_ref().unwrap().value();
                duties.deliver(&short_transfer_to_the_owner(&record));
                sent = true;
            }
        },
    );
    assert_eq!(bindings(), [Binding::Accept, Binding::Busy]);
    assert_eq!(super::roll_tests::starts(), 1);
    assert_eq!(left.exit, Exit::Rerun(crate::host::Rerun::Planned));
    assert_eq!(
        marks(),
        [
            (1, ExitStatus::Received),
            (1, ExitStatus::Draining),
            (1, ExitStatus::Restarting(Restart::Planned))
        ]
    );
}

/// Operation 2 at sequence 4: the short transfer toward the owner, sealed behind a request at sequence 3.
fn short_transfer_at_four(record: &ShardRecord) -> Vec<u8> {
    let target = record.owner;
    request_at(record, Kind::Transfer { target }, 2, 4, 1)
}

/// The remaining rows of the short restart for the transfer toward the owner. While a roll runs it binds `Busy`
/// and the entry shows no exit. Beside a requested restart that resumes in place it binds `Busy`, the same copy
/// then binds `LowSequence`, and a copy under a later sequence is accepted and reads `resumed-deadline`. A restart
/// sealed ahead of it and delivered behind it binds `LowSequence`. A restart sealed behind it and delivered ahead
/// of it runs, and the short transfer binds `LowSequence`.
#[test]
fn a_short_transfer_to_the_owner_meets_a_roll_a_resume_and_a_wanted_request_as_the_short_restart_does()
 {
    use crate::failover::report::{ExitStatus, Restart, Resume};
    let planned = Exit::Rerun(crate::host::Rerun::Planned);

    bindings();
    marks();
    let left = requested(
        (warm(), short_transfer_to_the_owner, |rolling| rolling),
        Answer::Commit,
        super::roll_tests::deadline(),
        |duties| duties.roll_due = true,
    );
    assert_eq!(bindings(), [Binding::Busy]);
    assert_eq!(left.exit, planned);
    assert_eq!(marks(), [], "a roll and a refused request record no exit");

    let unnamed = warm();
    crate::failover::takeover::tests::designate(&unnamed.0, None);
    let mut phase = 0;
    let left = requested_with(
        (unnamed, restart_request, at_open),
        Answer::Commit,
        Built::BOTH,
        super::roll_tests::deadline(),
        |_| {},
        |slot| {
            let taken = BOUND.with(|cell| !cell.borrow().is_empty());
            let resumed = super::roll_tests::resumed_reason().is_some();
            if (taken && phase == 0) || (resumed && phase == 1) {
                let duties = slot.as_mut().unwrap();
                let record = *duties.read.as_ref().unwrap().value();
                duties.deliver(&short_transfer_to_the_owner(&record));
                if phase == 1 {
                    let target = record.owner;
                    duties.deliver(&request_at(&record, Kind::Transfer { target }, 2, 3, 1));
                }
                phase += 1;
            }
        },
    );
    assert_eq!(
        bindings(),
        [
            Binding::Accept,
            Binding::Busy,
            Binding::LowSequence,
            Binding::Accept
        ]
    );
    assert_eq!(left.exit, Exit::Stopped);
    assert_eq!(
        marks(),
        [
            (1, ExitStatus::Received),
            (1, ExitStatus::Resumed(Resume::Store)),
            (2, ExitStatus::Received),
            (2, ExitStatus::Resumed(Resume::Deadline))
        ]
    );

    let mut sent = false;
    let left = requested_with(
        (warm(), short_transfer_at_four, at_open),
        Answer::Commit,
        Built::BOTH,
        super::roll_tests::deadline(),
        |_| {},
        |slot| {
            if !sent && super::roll_tests::resumed_reason().is_some() {
                let duties = slot.as_mut().unwrap();
                let record = *duties.read.as_ref().unwrap().value();
                duties.deliver(&request_at(&record, Kind::Restart, 5, 3, u32::MAX));
                sent = true;
            }
        },
    );
    assert_eq!(bindings(), [Binding::Accept, Binding::LowSequence]);
    assert_eq!(left.exit, Exit::Stopped);
    assert_eq!(
        marks(),
        [
            (2, ExitStatus::Received),
            (2, ExitStatus::Resumed(Resume::Deadline))
        ]
    );

    let mut sent = false;
    let left = requested_with(
        (warm(), wanted_restart, at_open),
        Answer::Commit,
        Built::BOTH,
        super::roll_tests::deadline(),
        |_| {},
        |slot| {
            let taken = BOUND.with(|cell| !cell.borrow().is_empty());
            if taken && !sent {
                let duties = slot.as_mut().unwrap();
                let record = *duties.read.as_ref().unwrap().value();
                duties.deliver(&short_transfer_at_four(&record));
                sent = true;
            }
        },
    );
    assert_eq!(bindings(), [Binding::Accept, Binding::LowSequence]);
    assert_eq!(left.exit, planned);
    assert_eq!(
        marks(),
        [
            (5, ExitStatus::Received),
            (5, ExitStatus::Draining),
            (5, ExitStatus::Restarting(Restart::Planned))
        ]
    );
}

fn never(_: bool) -> bool {
    false
}

/// The stage of a tenure's second pass at which a transfer request reaches the tenure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Meets {
    /// The walk is under way and the stage holds no slot yet.
    Walk,
    /// The first unit's write is at the device.
    FirstUnit,
    /// The first unit read back equal and the last unit's write waits for the policy's pace.
    Between,
    /// The last unit's write is at the device.
    LastUnit,
    /// The Publish is on the lane.
    Published,
}

/// The planned exit that meets the pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asks {
    Transfer,
    Restart,
    Roll,
}

#[derive(Debug)]
struct Met {
    exit: Exit,
    /// The owner the store's record names after the tenure.
    owner: crate::failover::records::Host,
    /// The passes the tenure published and abandoned.
    passes: (u64, u64),
    /// The turn clock at the request's delivery and at the first turn with the transfer's handoff outstanding.
    delivered_at: Option<u64>,
    handed_at: Option<u64>,
    /// The slots the possibly-named set held quarantined on the tenure's last turn with the set on the owner thread.
    quarantined: usize,
    /// The kind of exit the machine ran.
    started: Option<crate::failover::planned::ExitKind>,
}

/// The microseconds between two unit writes of the capture policy [`a_move_that_meets`] gives its tenure.
const SPACED_US: u64 = 20_000;

/// Runs a tenure of the warm volume whose capture policy stages one unit write each [`SPACED_US`]. Its first pass
/// publishes the checkpoint its record then names, one record more enters the log, and its second pass starts on
/// the byte trigger. The transfer request is delivered on the first turn that ends with that pass at `meets`.
fn a_move_that_meets(meets: Meets) -> Met {
    an_exit_that_meets(Asks::Transfer, meets)
}

/// [`a_move_that_meets`] for the exit `asks` names: the request is delivered, or the tenure's roll falls due, on
/// the first turn that ends with the second pass at `meets`.
fn an_exit_that_meets(asks: Asks, meets: Meets) -> Met {
    an_exit_that_meets_under(asks, meets, None, 0, None)
}

type Looks = dyn Fn(&TestOwner<'_>, &mut TestDuties<'_>);

struct Gap {
    met: u64,
    behind: u64,
    lets: u64,
    admits: Box<Looks>,
}

/// [`an_exit_that_meets`] over duties that compose their next start from `next`. After the second pass reaches
/// `meets` and ends, the tenure starts `more` passes one at a time. When `more > 0`, the probe stops the run once
/// `2 + more` passes have published or abandoned.
fn an_exit_that_meets_under(
    asks: Asks,
    meets: Meets,
    next: Option<Box<dyn super::Composes>>,
    more: u64,
    gap: Option<Gap>,
) -> Met {
    use super::capture::{Pass, Unit};
    const QUIET: u64 = 3;
    let state = Rc::new(Cell::new((0_u64, 0_u64)));
    let mut ended_at = None::<u64>;
    let mut met_cut = None::<u64>;
    let delivered_at = Rc::new(Cell::new(None::<u64>));
    let handed_at = Rc::new(Cell::new(None::<u64>));
    let passes = Rc::new(Cell::new((0_u64, 0_u64)));
    let quarantined = Rc::new(Cell::new(0_usize));
    let probe = (
        delivered_at.clone(),
        handed_at.clone(),
        passes.clone(),
        quarantined.clone(),
    );
    let left = probed(
        move |turn| {
            let Turn {
                owner, duties, now, ..
            } = turn;
            let (delivered_at, handed_at, counts, quarantined) = &probe;
            let storage = owner.storage();
            let opened = duties.open() == super::Open::Opened;
            let cut = duties.own_cut(owner).map(|(_, cut)| cut);
            let named = cut.is_some();
            let idle = storage.with_suffix(|log| log.idle()) == Ok(true);
            if owner.transfer().is_some() && handed_at.get().is_none() {
                handed_at.set(Some(now));
            }
            if let super::Set::Here(possible) = &duties.possible {
                quarantined.set(possible.quarantined().len());
            }
            let read = duties.read.as_ref().map(|read| *read.value());
            let capture = duties.capture.as_mut().unwrap();
            if let Some(gap) = &gap {
                capture.lets = gap.lets;
            }
            counts.set((capture.published, capture.abandoned));
            let ended = capture.published + capture.abandoned;
            let met_at = delivered_at.get();
            let above = || {
                let head = storage.with_suffix(|log| log.head()).ok()?;
                Some(head - met_cut.or(cut)?)
            };
            if let (Some(gap), Some(_)) = (&gap, met_at) {
                match above() {
                    Some(above) if above < gap.behind && idle => {
                        let appended = storage.probe_append(now * 1_000);
                        assert!(matches!(appended, Some(Ok(_))), "{appended:?}");
                    }
                    Some(above) if above >= gap.behind && ended == 2 => {
                        (gap.admits)(owner, duties);
                    }
                    _ => {}
                }
            }
            let capture = duties.capture.as_mut().unwrap();
            if met_at.is_some() && ended >= 2 + more {
                // The run goes on four view periods behind the last pass, so a due roll asks its admission again.
                let from = *ended_at.get_or_insert(now);
                let lingered = now >= from + 4 * crate::host::duties::tests::TEST_VIEW_US;
                if more > 0 && lingered {
                    STOP_AT.set(Some(0));
                }
                return;
            }
            let resting = matches!(capture.pass, Pass::Idle);
            let (mut records, mut asked) = state.get();
            let append = || {
                let appended = storage.probe_append(now * 1_000);
                assert!(matches!(appended, Some(Ok(_))), "{appended:?}");
            };
            if opened && records < QUIET {
                append();
                records += 1;
            } else if opened && resting && idle && asked == ended && (ended < 2 || met_at.is_some())
            {
                let short =
                    (gap.as_ref()).is_some_and(|gap| above().is_none_or(|above| above < gap.met));
                if ended >= 1 && (records < QUIET + ended || short) {
                    if named {
                        append();
                        records += 1;
                    }
                } else {
                    capture.policy.changed_bytes(u64::MAX);
                    asked += 1;
                }
            }
            state.set((records, asked));
            if met_at.is_some() {
                return;
            }
            let met = match (&capture.pass, meets) {
                (
                    Pass::Writing {
                        unit: Unit::Written(0),
                        ..
                    },
                    Meets::FirstUnit,
                )
                | (
                    Pass::Writing {
                        unit: Unit::Write(1),
                        ..
                    },
                    Meets::Between,
                )
                | (
                    Pass::Writing {
                        unit: Unit::Written(1),
                        ..
                    },
                    Meets::LastUnit,
                )
                | (Pass::Publishing { .. }, Meets::Published)
                | (Pass::Walking { .. }, Meets::Walk) => ended == 1,
                _ => false,
            };
            if let (true, Some(record)) = (met, read) {
                match asks {
                    Asks::Transfer => duties.deliver(&transfer_request(&record)),
                    Asks::Restart => duties.deliver(&restart_request(&record)),
                    Asks::Roll => duties.roll_due = true,
                }
                duties.view_at = 0;
                delivered_at.set(Some(now));
                met_cut = cut;
            }
        },
        || {
            let run = || {
                requested_with(
                    (warm(), transfer_request, never),
                    Answer::Commit,
                    Built::BOTH,
                    super::roll_tests::deadline(),
                    |slot| {
                        let spaced = super::capture_tests::policy_paced(
                            super::step_tests::NEVER,
                            (1 << 12, 1 << 12),
                            1 << 12,
                            SPACED_US * 1_000,
                        );
                        let duties = slot.as_mut().unwrap();
                        duties.capture.as_mut().unwrap().policy = spaced;
                        if let Some(next) = next {
                            *slot = slot.take().map(|duties| duties.composing(next));
                        }
                    },
                    |_| {},
                )
            };
            let left = run();
            STOP_AT.set(None);
            left
        },
    );
    Met {
        exit: left.exit,
        owner: left.record.owner,
        passes: passes.get(),
        delivered_at: delivered_at.get(),
        handed_at: handed_at.get(),
        quarantined: quarantined.get(),
        started: left.started,
    }
}

/// What a transfer that took the standing checkpoint left: the handed-over record, one published pass and one
/// abandoned, and the handoff outstanding within `within_us` of the request's delivery.
fn took_the_standing_checkpoint(met: &Met, within_us: u64) {
    let c = crate::failover::takeover::tests::c_host();
    assert_eq!(met.exit, Exit::Stopped, "{met:?}");
    assert_eq!(met.owner, c, "{met:?}");
    assert_eq!(
        met.passes,
        (1, 1),
        "the second pass ended unpublished: {met:?}"
    );
    let (Some(delivered), Some(handed)) = (met.delivered_at, met.handed_at) else {
        panic!("the request was delivered and the tenure withdrew: {met:?}");
    };
    assert!(
        handed - delivered <= within_us,
        "the withdrawal follows the request by {} us: {met:?}",
        handed - delivered
    );
}

/// A transfer whose request reaches the tenure while the first unit of a spaced pass is at the device takes the
/// standing checkpoint: the pass ends once that command returned, a write was staged, so its slot is quarantined,
/// and the tenure withdraws inside the time the pass would have waited for its second unit write.
#[test]
fn a_move_that_meets_a_spaced_pass_at_its_first_unit_takes_the_standing_checkpoint() {
    let met = a_move_that_meets(Meets::FirstUnit);
    took_the_standing_checkpoint(&met, SPACED_US / 4);
    assert_eq!(met.quarantined, 1, "{met:?}");
}

/// The same request in the wait between the pass's two unit writes.
#[test]
fn a_move_that_meets_a_spaced_pass_between_its_units_takes_the_standing_checkpoint() {
    let met = a_move_that_meets(Meets::Between);
    took_the_standing_checkpoint(&met, SPACED_US / 4);
    assert_eq!(met.quarantined, 1, "{met:?}");
}

/// The same request while the pass's last unit write is at the device: the command returns first, and the pass
/// ends ahead of its Publish.
#[test]
fn a_move_that_meets_a_spaced_pass_at_its_last_unit_takes_the_standing_checkpoint() {
    let met = a_move_that_meets(Meets::LastUnit);
    took_the_standing_checkpoint(&met, SPACED_US / 4);
    assert_eq!(met.quarantined, 1, "{met:?}");
}

/// A request that reaches the tenure behind the pass's Publish waits for that Publish: both passes publish, none
/// is abandoned, and the transfer commits over the checkpoint the second pass published.
#[test]
fn a_move_that_meets_a_pass_behind_its_publish_waits_for_the_publish() {
    let met = a_move_that_meets(Meets::Published);
    let c = crate::failover::takeover::tests::c_host();
    assert_eq!(met.exit, Exit::Stopped, "{met:?}");
    assert_eq!(met.owner, c, "{met:?}");
    assert_eq!(met.passes, (2, 0), "{met:?}");
}

/// The same request while the pass walks: the pass ends at its first unit write, still unstaged, so its stage
/// frees the slot it reserved and the set quarantines none.
#[test]
fn a_move_that_meets_a_pass_in_its_walk_takes_the_standing_checkpoint_and_frees_the_slot() {
    let met = a_move_that_meets(Meets::Walk);
    took_the_standing_checkpoint(&met, SPACED_US / 4);
    assert_eq!(met.quarantined, 0, "{met:?}");
}

/// A requested restart that reaches the tenure in the wait between the pass's two unit writes takes the standing
/// checkpoint as the move does: the pass ends unpublished and the tenure restarts.
#[test]
fn a_restart_that_meets_a_spaced_pass_between_its_units_takes_the_standing_checkpoint() {
    let met = an_exit_that_meets(Asks::Restart, Meets::Between);
    assert_eq!(
        met.exit,
        Exit::Rerun(crate::host::Rerun::Planned),
        "{met:?}"
    );
    assert_eq!(
        met.started,
        Some(crate::failover::planned::ExitKind::Restart),
        "{met:?}"
    );
    assert_eq!(met.passes, (1, 1), "{met:?}");
}

/// A roll that falls due in the same wait starts with no publication of its own, over the standing checkpoint,
/// behind the pass it dropped.
#[test]
fn a_roll_that_falls_due_between_the_units_of_a_spaced_pass_takes_the_standing_checkpoint() {
    let met = an_exit_that_meets(Asks::Roll, Meets::Between);
    assert_eq!(
        met.exit,
        Exit::Rerun(crate::host::Rerun::Planned),
        "{met:?}"
    );
    assert_eq!(
        met.started,
        Some(crate::failover::planned::ExitKind::Roll { publish: false }),
        "{met:?}"
    );
    assert_eq!(met.passes, (1, 1), "{met:?}");
}

/// The pass inside which the first restart of [`a_restart_sent_again`] ends at its deadline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum First {
    MeetsAPass,
    StartsItsExit,
}

/// What [`a_restart_sent_again`] showed.
#[derive(Debug)]
struct Again {
    exit: Exit,
    /// The passes the tenure published and abandoned.
    passes: (u64, u64),
    /// At the second request: the log's head, the record's cut and half the delta region.
    met: Option<(u64, u64, u64)>,
    /// The record the store holds after the tenure.
    record: ShardRecord,
    /// The session of the tenure.
    session: Option<u64>,
    /// The sample of the turn that resumed the first restart `deadline`, and the end of the minute of
    /// REQUEST-AGAIN that the roll held behind that turn.
    resumed: Option<(u64, Option<u64>)>,
    /// The machines the tenure's restarts started.
    starts: u32,
}

/// Runs the tenure of [`an_exit_that_meets`] with `above` blocks appended behind its first publication, so its
/// log's head stands that far above the record's cut, and with the capture's `lets` held at `lets`. A restart
/// whose own deadline is 1 ms reaches the tenure in the wait between the second pass's two unit writes and resumes
/// `deadline`. A second restart is delivered on the first turn behind that resume on which the pass stands at
/// `meets`, with the end of the resume's 60 seconds moved `aged_us` back. Under [`RESUME_PAUSE_US`] each turn of
/// the first restart behind its acceptance, while it waits accepted and while its machine runs, pauses that long
/// between its sample and its steps.
fn a_restart_sent_again(
    above: u64,
    lets: u64,
    meets: Meets,
    (first, aged_us): (First, u64),
) -> Again {
    use super::capture::{Pass, Unit};
    use crate::failover::report::Resume;
    const QUIET: u64 = 3;
    let met = Rc::new(Cell::new(None::<(u64, u64, u64)>));
    let passes = Rc::new(Cell::new((0_u64, 0_u64)));
    let session = Rc::new(Cell::new(None::<u64>));
    let stamped = Rc::new(Cell::new(None::<(u64, Option<u64>)>));
    let probe = (
        met.clone(),
        passes.clone(),
        session.clone(),
        stamped.clone(),
    );
    let (mut records, mut asked, mut phase) = (0_u64, 0_u64, 0_u8);
    let left = probed(
        move |turn| {
            let Turn {
                owner, duties, now, ..
            } = turn;
            let (met, counts, session, stamped) = &probe;
            let storage = owner.storage();
            session.set(Some(owner.tenure().get()));
            let opened = duties.open() == super::Open::Opened;
            let cut = duties.own_cut(owner).map(|(_, cut)| cut);
            let idle = storage.with_suffix(|log| log.idle()) == Ok(true);
            let ends = storage.with_suffix(|log| (log.head(), log.exit_reach()));
            let over = cut
                .zip(ends.ok())
                .map(|(cut, (head, half))| (head, cut, half));
            let read = duties.read.as_ref().map(|read| *read.value());
            let resumed = super::roll_tests::resumed_reason() == Some(Resume::Deadline);
            let accepted = duties.restart_accepted();
            let running = duties.roll_active();
            if resumed && stamped.get().is_none() {
                let until = duties.rolling.as_ref().and_then(|roll| roll.again_until);
                stamped.set(Some((now, until)));
            }
            let capture = duties.capture.as_mut().unwrap();
            capture.lets = lets;
            counts.set((capture.published, capture.abandoned));
            let ended = capture.published + capture.abandoned;
            let resting = matches!(capture.pass, Pass::Idle);
            let between = matches!(
                capture.pass,
                Pass::Writing {
                    unit: Unit::Write(1),
                    ..
                }
            );
            let stands = match meets {
                Meets::Published => matches!(capture.pass, Pass::Publishing { .. }),
                _ => between,
            };
            let append = || {
                let appended = storage.probe_append(now * 1_000);
                assert!(matches!(appended, Some(Ok(_))), "{appended:?}");
            };
            let quiet = opened && resting && idle;
            match phase {
                0 if opened && records < QUIET => {
                    append();
                    records += 1;
                }
                0 if quiet && asked == 0 => {
                    capture.policy.changed_bytes(u64::MAX);
                    asked = 1;
                }
                0 if ended == 1 && cut.is_some() => phase = 1,
                1 if quiet && over.is_some_and(|(head, cut, _)| head - cut >= above) => match first
                {
                    First::MeetsAPass => {
                        capture.policy.changed_bytes(u64::MAX);
                        phase = 2;
                    }
                    First::StartsItsExit => {
                        let record = read.expect("the tenure holds its record");
                        duties.deliver(&request_at(&record, Kind::Restart, 2, 2, 300));
                        duties.view_at = 0;
                        phase = 3;
                    }
                },
                1 if quiet => append(),
                2 if between => {
                    let record = read.expect("the tenure holds its record");
                    duties.deliver(&request_at(&record, Kind::Restart, 2, 2, 100));
                    duties.view_at = 0;
                    phase = 3;
                }
                3 if resumed && stands => {
                    let record = read.expect("the tenure holds its record");
                    met.set(over);
                    let roll = duties.rolling.as_mut().unwrap();
                    roll.again_until = roll.again_until.map(|until| until.saturating_sub(aged_us));
                    duties.deliver(&request_at(&record, Kind::Restart, 3, 3, u32::MAX));
                    duties.view_at = 0;
                    phase = 4;
                }
                3 if resumed && quiet => capture.policy.changed_bytes(u64::MAX),
                3 if !resumed && (accepted || running) => PAUSE_US.set(RESUME_PAUSE_US.get()),
                _ => {}
            }
        },
        || {
            with_cell(&SERVES_ON, true, || {
                requested_with(
                    (warm(), transfer_request, never),
                    Answer::Commit,
                    Built::BOTH,
                    super::roll_tests::deadline(),
                    |slot| {
                        let spaced = super::capture_tests::policy_paced(
                            super::step_tests::NEVER,
                            (1 << 12, 1 << 12),
                            1 << 12,
                            SPACED_US * 1_000,
                        );
                        slot.as_mut().unwrap().capture.as_mut().unwrap().policy = spaced;
                    },
                    |_| {},
                )
            })
        },
    );
    Again {
        exit: left.exit,
        passes: passes.get(),
        met: met.get(),
        record: left.record,
        session: session.get(),
        resumed: stamped.get(),
        starts: super::roll_tests::starts(),
    }
}

/// The blocks [`a_restart_sent_again`] holds above the cut: one more than half the delta region.
fn past_half() -> u64 {
    crate::storage::warm_sim::region() / 2 + 1
}

/// A restart sent again behind a `resumed-deadline` meets a pass between its unit writes, over a checkpoint of
/// the tenure whose cut lies more than half the delta region under the log's head and inside the region less
/// what a pass lets in. It drops that pass and restarts over the standing checkpoint: the tenure ends planned
/// with one pass published and one abandoned, the record keeps the cut the request met, and the tenure's suffix
/// is certified to the head the request met or past it, so a start replays every block of the tenure.
#[test]
fn a_restart_sent_again_drops_the_pass_within_the_region_less_what_a_pass_lets_in() {
    let margin = super::step_tests::wide().margin;
    let met = (First::MeetsAPass, 0);
    let again = a_restart_sent_again(past_half(), margin, Meets::Between, met);
    let (head, cut, half) = again.met.expect("the second request was delivered");
    assert!(
        head - cut > half && head - cut <= 2 * half - margin,
        "the premise: {again:?}"
    );
    assert_eq!(
        again.exit,
        Exit::Rerun(crate::host::Rerun::Planned),
        "{again:?}"
    );
    assert_eq!(again.passes, (1, 1), "the second pass ended unpublished");
    assert_eq!(again.record.cut, cut, "the standing checkpoint: {again:?}");
    let own = |suffix: &&crate::failover::records::Suffix| Some(suffix.session) == again.session;
    let certified = (again.record.ancestry.as_slice().iter()).find(own);
    assert!(
        certified.is_some_and(|suffix| suffix.certified >= head),
        "every block the request met is certified: {again:?}"
    );
}

/// The same request past that reach, where a pass lets in the whole region, and one whose resume lies 60 seconds
/// back, wait for the pass as a first request does: both passes publish and the restart takes the second's
/// checkpoint.
#[test]
fn a_restart_sent_again_past_the_reach_or_a_minute_later_waits_for_the_pass() {
    let margin = super::step_tests::wide().margin;
    let region = crate::storage::warm_sim::region();
    for (lets, aged_us) in [(region, 0), (margin, 60_000_000)] {
        let met = (First::MeetsAPass, aged_us);
        let again = a_restart_sent_again(past_half(), lets, Meets::Between, met);
        let (head, cut, half) = again.met.expect("the second request was delivered");
        assert!(head - cut > half, "the premise: {again:?}");
        assert_eq!(
            again.exit,
            Exit::Rerun(crate::host::Rerun::Planned),
            "{again:?}"
        );
        assert_eq!(again.passes, (2, 0), "lets {lets}, aged {aged_us}");
        assert!(again.record.cut > cut, "the second pass's cut: {again:?}");
    }
}

#[test]
fn a_restart_sent_again_behind_one_that_ended_inside_its_exit_drops_a_pass_within_the_same_reach() {
    let margin = super::step_tests::wide().margin;
    let started = (First::StartsItsExit, 0);
    let again = a_restart_sent_again(past_half(), margin, Meets::Between, started);
    let (head, cut, half) = again.met.expect("the second request was delivered");
    assert!(head - cut > half, "premise: {again:?}");
    assert_eq!(
        (&again.exit, again.passes),
        (&Exit::Rerun(crate::host::Rerun::Planned), (1, 1)),
        "the first restart started its machine and ended at its deadline, and the second drops the pass behind it: {again:?}"
    );
    assert_eq!(again.record.cut, cut, "the standing checkpoint: {again:?}");
}

/// The request sent again while the pass's Publish is on the lane waits for that Publish, inside the reach too.
#[test]
fn a_restart_sent_again_at_the_pass_s_publish_waits_for_the_publish() {
    let margin = super::step_tests::wide().margin;
    let met = (First::MeetsAPass, 0);
    let again = a_restart_sent_again(past_half(), margin, Meets::Published, met);
    assert!(again.met.is_some(), "the second request was delivered");
    assert_eq!(
        again.exit,
        Exit::Rerun(crate::host::Rerun::Planned),
        "{again:?}"
    );
    assert_eq!(again.passes, (2, 0), "{again:?}");
}

/// The minute of REQUEST-AGAIN counts from the reading that resumed the first restart at its deadline. The turn
/// that resumes it here pauses between its sample and its steps, and the second restart is received a minute or
/// more behind that turn's sample and less than a minute behind the reading that judged the deadline, which is
/// inside the minute from the resume: it drops the pass within a request-again's reach, as
/// [`a_restart_sent_again_drops_the_pass_within_the_region_less_what_a_pass_lets_in`] states. A window stamped
/// from the resuming turn's sample has ended by the pause, and the restart waits for the pass as a first request
/// does. The control: the same restart a minute behind that reading waits for the pass.
#[test]
fn a_restart_sent_again_inside_the_minute_behind_a_resume_that_paused_ahead_of_its_step_drops_the_pass()
 {
    const PAUSE: u64 = 10 * crate::host::serve::loop_tests::ROUND_US;
    const MINUTE_US: u64 = 60_000_000;
    let margin = super::step_tests::wide().margin;
    let sent = |aged_us| {
        with_cell(&RESUME_PAUSE_US, PAUSE, || {
            let met = (First::MeetsAPass, aged_us);
            a_restart_sent_again(past_half(), margin, Meets::Between, met)
        })
    };
    let inside = sent(MINUTE_US - PAUSE);
    let (head, cut, half) = inside.met.expect("the second request was delivered");
    assert!(head - cut > half, "the premise: {inside:?}");
    assert_eq!(
        (&inside.exit, inside.passes),
        (&Exit::Rerun(crate::host::Rerun::Planned), (1, 1)),
        "received inside the minute behind the reading that resumed: {inside:?}"
    );
    assert_eq!(
        inside.record.cut, cut,
        "the standing checkpoint: {inside:?}"
    );
    let past = sent(MINUTE_US);
    assert_eq!(
        (&past.exit, past.passes),
        (&Exit::Rerun(crate::host::Rerun::Planned), (2, 0)),
        "the control, received a minute behind that reading: {past:?}"
    );
}

/// The end of the minute of REQUEST-AGAIN stands a minute behind the reading that judged a restart's deadline
/// passed, at the step that resumes the restart there. The turns of the first restart here pause between their
/// sample and their steps. A restart that waits accepted is resumed by the roll's step, which judges the passed
/// deadline itself, and one whose machine runs is resumed by its machine, on the time that the roll's step hands
/// it. Each leaves the end of the minute a minute behind that reading, which lies the pause behind the sample of
/// the resuming turn. A stamp from that sample ends the minute early by the pause.
#[test]
fn the_minute_of_a_restart_sent_again_counts_from_the_reading_that_judged_the_deadline_at_each_step_that_resumes()
 {
    const PAUSE: u64 = crate::host::serve::loop_tests::ROUND_US;
    const MINUTE_US: u64 = 60_000_000;
    let margin = super::step_tests::wide().margin;
    let stamps = [First::MeetsAPass, First::StartsItsExit].map(|first| {
        let again = with_cell(&RESUME_PAUSE_US, PAUSE, || {
            a_restart_sent_again(past_half(), margin, Meets::Between, (first, 0))
        });
        let (sampled, until) = again.resumed.expect("the first restart resumed");
        (first, again.starts, until.map(|until| until - sampled))
    });
    let minute = Some(PAUSE + MINUTE_US);
    assert_eq!(
        stamps,
        [
            (First::MeetsAPass, 1, minute),
            (First::StartsItsExit, 2, minute),
        ],
        "for each first restart: the machines the two restarts started, the first one's among them where it \
         ran, and the end of the minute behind the sample of the resuming turn"
    );
}

/// Which turn of [`request_held_to_its_deadline`] pauses between its sample and its steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Paused {
    /// The turn that accepts the request.
    AtTheReceipt,
    /// The first turn of the waiting request that samples the clock less than the pause ahead of the deadline.
    AheadOfTheDeadline,
}

/// What [`request_held_to_its_deadline`] read of its request: the sample of the turn that accepted it, the sample
/// of the turn that resumed it with the reason, and the readings of the turn clock behind the sample that the
/// accepting turn and the resuming turn each made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct HeldRequest {
    received: Option<u64>,
    resumed: Option<(u64, crate::failover::report::Resume)>,
    reads: (u32, u32),
}

/// The deadline of the request of [`request_held_to_its_deadline`].
const HELD_DEADLINE_US: u32 = 40_000;

/// The pause of [`request_held_to_its_deadline`], a tenth of its request's deadline.
const HELD_PAUSE_US: u64 = 4_000;

/// A restart request with its own deadline of [`HELD_DEADLINE_US`], under a cap far above it, whose first view the
/// lane holds, so the request waits accepted until its deadline resumes it ahead of any drain stage. The turn
/// `paused` names pauses for [`HELD_PAUSE_US`] between its sample and its steps, and the next turn samples the
/// clock behind that pause.
fn request_held_to_its_deadline(paused: Paused) -> HeldRequest {
    use super::capture::nanos;
    use super::capture_tests::policy_every;
    use super::step_tests::{NEVER, step_duties};
    use crate::failover::planned::Deadline;
    use crate::host::serve::loop_tests::staged_over;
    use crate::storage::owner_fixture::set_clock;

    super::roll_tests::reset();
    bindings();
    let deadline_us = u64::from(HELD_DEADLINE_US);
    let request = |record: &ShardRecord| {
        let deadline = NonZeroU32::new(HELD_DEADLINE_US).unwrap();
        sealed_by(record, Kind::Restart, 1, deadline)
    };
    let warm = crate::host::serve::tests::warm_volume_certified(0);
    staged_over(warm, |mut stage| {
        let cap = Deadline::new(1 << 40).unwrap();
        let mut duties = step_duties(&stage, Some(policy_every(NEVER))).requesting(key(), cap);
        let (storage, store) = (stage.storage, stage.store.clone());
        let skipped = Cell::new(0);
        let mut delivered = false;
        let mut held = HeldRequest {
            received: None,
            resumed: None,
            reads: (0, 0),
        };
        let (served, _) = stage.serve_until(
            |rounds, _, _| rounds.skip.set(rounds.skip.get() + skipped.take()),
            |owner, now| {
                if held.resumed.is_some() {
                    return Some(Exit::Stopped);
                }
                set_clock(storage, &[Some(nanos(now))]);
                if !delivered && duties.open() == super::Open::Opened {
                    delivered = true;
                    duties.deliver(&request(&record_of(&store)));
                    duties.lane.inline_mut().hold();
                }
                let pauses = match (paused, held.received) {
                    (Paused::AtTheReceipt, received) => received.is_none(),
                    (Paused::AheadOfTheDeadline, Some(received)) => {
                        now + HELD_PAUSE_US >= received + deadline_us
                    }
                    (Paused::AheadOfTheDeadline, None) => false,
                };
                let pause_us = if pauses { HELD_PAUSE_US } else { 0 };
                let (exit, reads) =
                    super::tests::turn_behind_a_pause(&mut duties, owner, now, pause_us);
                if held.received.is_none() && last_bound() == Some(Binding::Accept) {
                    (held.received, held.reads.0) = (Some(now), reads);
                    skipped.set(pause_us);
                } else if let Some(reason) = super::roll_tests::resumed_reason() {
                    (held.resumed, held.reads.1) = (Some((now, reason)), reads);
                } else if paused == Paused::AheadOfTheDeadline {
                    // A turn that paused ahead of the deadline and resumed nothing: the next one samples the
                    // clock behind that pause, at or past the deadline.
                    skipped.set(pause_us);
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(super::roll_tests::starts(), 0, "no machine started");
        held
    })
}

/// An accepted request's capped deadline is judged on the clock at the roll's step. The turn here that samples
/// the clock less than the pause ahead of the waiting request's deadline pauses past it before its steps: the
/// request resumes `deadline` in that turn, the first one whose step reads the clock at or past the deadline, and
/// in no turn behind it. Judging the deadline on the turn's sample would leave the request
/// accepted into a later turn, behind its deadline. The turn that accepts a request reads the turn clock behind
/// its sample twice, for the receipt and for the roll's step, and each turn of a waiting request once.
#[test]
fn a_waiting_request_whose_turn_pauses_past_its_deadline_resumes_in_that_turn() {
    use crate::failover::report::Resume;
    let held = request_held_to_its_deadline(Paused::AheadOfTheDeadline);
    let due = held.received.expect("the request was accepted") + u64::from(HELD_DEADLINE_US);
    let (resumed, reason) = held.resumed.expect("the request resumed");
    assert_eq!(reason, Resume::Deadline);
    let round = crate::host::serve::loop_tests::ROUND_US;
    let first = due - HELD_PAUSE_US;
    assert!(
        (first..first + round).contains(&resumed),
        "the request resumed in the turn sampled at {resumed}, and its deadline is {due}: the first turn whose \
         step reads the clock at or past the deadline is the one sampled at {first} or less than a round behind"
    );
    assert_eq!(
        held.reads,
        (2, 1),
        "the readings of the clock behind the sample in the accepting turn and in the resuming turn"
    );
}

/// A request's deadline counts from its receipt. The turn here that accepts the request pauses between its sample
/// and its steps, and the request resumes `deadline` on the first turn sampled at or past its deadline behind the
/// receipt. Counting the deadline from the accepting turn's sample would end it early by the pause.
#[test]
fn a_request_accepted_behind_a_pause_counts_its_deadline_from_its_receipt() {
    use crate::failover::report::Resume;
    let held = request_held_to_its_deadline(Paused::AtTheReceipt);
    let received = held.received.expect("the request was accepted") + HELD_PAUSE_US;
    let due = received + u64::from(HELD_DEADLINE_US);
    let (resumed, reason) = held.resumed.expect("the request resumed");
    assert_eq!(reason, Resume::Deadline);
    let round = crate::host::serve::loop_tests::ROUND_US;
    assert!(
        (due..due + round).contains(&resumed),
        "the request resumed in the turn sampled at {resumed}, and its deadline behind its receipt is {due}"
    );
    assert_eq!(
        held.reads,
        (2, 1),
        "the readings of the clock behind the sample in the accepting turn and in the resuming turn"
    );
}

/// Each step of a turn reads the turn clock at its own place. The clock here moves by the request's whole deadline
/// at each reading of the accepting turn: the receipt is that turn's first reading, and the roll's step judges the
/// deadline on the second, which lies the deadline behind the receipt, so the request resumes `deadline` in the
/// turn that accepted it. A turn that took the receipt and the deadline's judgment from one reading, or the
/// receipt behind the roll's step, reads the request inside its deadline and leaves it accepted. A case clock that
/// gives each reading of a turn one value tells none of these apart.
#[test]
fn a_request_whose_deadline_passes_between_its_receipt_and_the_roll_s_step_resumes_in_the_accepting_turn()
 {
    use super::capture_tests::policy_every;
    use super::step_tests::{NEVER, step_duties};
    use crate::failover::planned::Deadline;
    use crate::failover::report::{ExitStatus, Resume};
    use crate::host::serve::loop_tests::staged_over;
    use crate::host::turns::TurnTime;

    super::roll_tests::reset();
    bindings();
    let deadline_us = u64::from(HELD_DEADLINE_US);
    let warm = crate::host::serve::tests::warm_volume_certified(0);
    let (accepted_at, answers, left) = staged_over(warm, |mut stage| {
        let cap = Deadline::new(1 << 40).unwrap();
        let mut duties = step_duties(&stage, Some(policy_every(NEVER))).requesting(key(), cap);
        let store = stage.store.clone();
        let mut left = None;
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                if left.is_some() {
                    return Some(Exit::Stopped);
                }
                if duties.open() != super::Open::Opened {
                    return duties.turn(owner, now);
                }
                let deadline = NonZeroU32::new(HELD_DEADLINE_US).unwrap();
                duties.deliver(&sealed_by(&record_of(&store), Kind::Restart, 1, deadline));
                duties.lane.inline_mut().hold();
                let moving = |n: u32| TurnTime::Read(now + deadline_us * u64::from(n));
                let (exit, answers) = super::tests::turn_answered(&mut duties, owner, now, moving);
                let shown = owner.report_entry(now, &duties.observed());
                let status = shown.and_then(|entry| entry.exit).map(|exit| exit.status);
                let resumed = super::roll_tests::resumed_reason();
                left = Some((now, answers, (last_bound(), resumed, status)));
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        left.expect("the open reached `Opened`")
    });
    assert_eq!(
        answers,
        [accepted_at + deadline_us, accepted_at + 2 * deadline_us].map(TurnTime::Read),
        "the accepting turn's readings behind its sample: the receipt, then the roll's step"
    );
    assert_eq!(
        left,
        (
            Some(Binding::Accept),
            Some(Resume::Deadline),
            Some(ExitStatus::Resumed(Resume::Deadline))
        ),
        "the binding, the reason the request resumed for in its accepting turn, and the status the report shows"
    );
}

/// The step of a turn clock that gave no reading, one millisecond.
const FAILED_STEP_US: u64 = 1_000;

/// How the turn of [`a_waiting_transfer_on_a_step`] whose clock gives no reading stands to the transfer's deadline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OnAStep {
    /// The turn's sample is a reading at or past the deadline, and the roll's step is answered a step behind it.
    SampledAtTheDeadline,
    /// The turn's sample stands ahead of the deadline, as the sample of a turn does whose clock gave none, and the
    /// roll's step is answered a step whose value has reached the deadline.
    SampledAheadOfIt,
}

/// What [`a_waiting_transfer_on_a_step`] read behind the turn whose roll's step got no reading, and behind the turn
/// after it, whose clock reads.
#[derive(Debug, PartialEq, Eq)]
struct SteppedPast {
    /// The exit the duties returned on the turn with no reading, with the authority's state and the owner's drain
    /// stage behind it.
    turn: (
        Option<Exit>,
        crate::failover::serving::State,
        Option<crate::net::DrainStage>,
    ),
    /// The reason the transfer resumed for on that turn, and the status the owner's report shows of it behind it.
    resumed: (
        Option<crate::failover::report::Resume>,
        Option<crate::failover::report::ExitStatus>,
    ),
    /// The machines the tenure started through that turn.
    starts: u32,
    /// The bindings the ledger gave on the next turn: to the same transfer, delivered again, and to a restart of a
    /// higher sequence.
    later: Vec<Binding>,
}

/// A transfer with its own deadline of [`HELD_DEADLINE_US`] whose first view the lane holds, so it waits accepted
/// with the authority serving. The first turn that stands to its deadline as `stepped` says gets no reading of the
/// turn clock at the roll's step: the clock answers a step, the last value and one step more. The turn behind it
/// reads the clock, and is delivered the same transfer again and a restart of a higher sequence.
fn a_waiting_transfer_on_a_step(stepped: OnAStep) -> SteppedPast {
    use super::capture::nanos;
    use super::capture_tests::policy_every;
    use super::step_tests::{NEVER, step_duties};
    use crate::failover::planned::Deadline;
    use crate::host::serve::loop_tests::staged_over;
    use crate::host::turns::TurnTime;
    use crate::storage::owner_fixture::set_clock;

    super::roll_tests::reset();
    bindings();
    let deadline = NonZeroU32::new(HELD_DEADLINE_US).unwrap();
    let target = crate::failover::takeover::tests::c_host();
    let transfer = |record: &ShardRecord| sealed_by(record, Kind::Transfer { target }, 1, deadline);
    let warm = crate::host::serve::tests::warm_volume_certified(0);
    staged_over(warm, |mut stage| {
        let cap = Deadline::new(1 << 40).unwrap();
        let mut duties = step_duties(&stage, Some(policy_every(NEVER))).requesting(key(), cap);
        let (storage, store) = (stage.storage, stage.store.clone());
        let (mut received, mut on_step, mut later) = (None::<u64>, None::<SteppedPast>, None);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                if later.is_some() {
                    return Some(Exit::Stopped);
                }
                set_clock(storage, &[Some(nanos(now))]);
                let record = record_of(&store);
                if on_step.is_some() {
                    duties.deliver(&transfer(&record));
                    duties.deliver(&sealed_by(&record, Kind::Restart, 2, deadline));
                    let exit = duties.turn(owner, now);
                    later = Some(bindings());
                    return exit;
                }
                if received.is_none() && duties.open() == super::Open::Opened {
                    duties.deliver(&transfer(&record));
                    duties.lane.inline_mut().hold();
                }
                let due = received.map(|received| received + u64::from(HELD_DEADLINE_US));
                let value = due.and_then(|due| match stepped {
                    OnAStep::SampledAtTheDeadline => (now >= due).then_some(now + FAILED_STEP_US),
                    OnAStep::SampledAheadOfIt => {
                        (now + HELD_PAUSE_US >= due).then_some(now + HELD_PAUSE_US)
                    }
                });
                let Some(value) = value else {
                    let exit = duties.turn(owner, now);
                    if received.is_none() && last_bound() == Some(Binding::Accept) {
                        received = Some(now);
                    }
                    return exit;
                };
                assert_eq!(
                    due.is_some_and(|due| now < due),
                    stepped == OnAStep::SampledAheadOfIt,
                    "the premise: where the turn's sample stands to the deadline"
                );
                let exit = duties.turn_reading(owner, now, &mut || TurnTime::Stepped(value));
                let shown = owner.report_entry(now, &duties.observed());
                on_step = Some(SteppedPast {
                    turn: (
                        exit.clone(),
                        owner.authority_report().state,
                        owner.draining(),
                    ),
                    resumed: (
                        super::roll_tests::resumed_reason(),
                        shown.and_then(|entry| entry.exit).map(|exit| exit.status),
                    ),
                    starts: super::roll_tests::starts(),
                    later: Vec::new(),
                });
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        SteppedPast {
            later: later.expect("a turn behind the one with no reading"),
            ..on_step.expect("the transfer waited to its deadline")
        }
    })
}

/// An answer of the turn clock that is no reading ends a wait (STEP-READING). An accepted transfer waits here with
/// the authority serving, and the roll's step of one turn is answered a step of a clock that gave no reading, whose
/// value has reached the transfer's deadline: the transfer resumes `deadline` on that turn, as it does on a
/// reading, with no machine started, no drain stage and the authority serving, and the owner's report shows it
/// resumed. That holds where the turn's sample read at the deadline, which alone proves the deadline passed, and
/// where the sample stands ahead of it and the step's value alone has reached it. The next turn reads the clock:
/// the ledger binds the ended transfer as a repeat and accepts a restart, so the tenure serves on and takes the
/// next request. An owner that judged no deadline on a step would leave the transfer received past its deadline
/// and refuse the restart as busy; one that judged the step's deadline on the turn's sample would resume in the
/// first history and not in the second.
#[test]
fn an_accepted_transfer_resumes_deadline_on_a_turn_whose_step_s_value_has_reached_it_with_no_reading()
 {
    use crate::failover::report::{ExitStatus, Resume};
    use crate::failover::serving::State;
    for stepped in [OnAStep::SampledAtTheDeadline, OnAStep::SampledAheadOfIt] {
        assert_eq!(
            a_waiting_transfer_on_a_step(stepped),
            SteppedPast {
                turn: (None, State::Serving, None),
                resumed: (
                    Some(Resume::Deadline),
                    Some(ExitStatus::Resumed(Resume::Deadline))
                ),
                starts: 0,
                later: vec![Binding::Repeat, Binding::Accept],
            },
            "{stepped:?}"
        );
    }
}

/// What one turn of [`a_transfer_whose_view_came`] left: the machines the tenure started so far, the reason an exit
/// resumed for, and the status the owner's report shows of the transfer.
type LeftByATurn = (
    u32,
    Option<crate::failover::report::Resume>,
    Option<crate::failover::report::ExitStatus>,
);

/// A transfer whose first view comes back, so its machine starts inside its deadline. Returns what each turn behind
/// the accepting one left, through the first turn that started the machine. The turn numbered `unread` behind the
/// accepting one, counted from one, gets no reading of the turn clock: each answer is a step inside the deadline.
fn a_transfer_whose_view_came(unread: Option<usize>) -> Vec<LeftByATurn> {
    use super::capture::nanos;
    use super::capture_tests::policy_every;
    use super::step_tests::{NEVER, step_duties};
    use crate::failover::planned::Deadline;
    use crate::host::serve::loop_tests::staged_over;
    use crate::host::turns::TurnTime;
    use crate::storage::owner_fixture::set_clock;

    super::roll_tests::reset();
    bindings();
    let target = crate::failover::takeover::tests::c_host();
    let warm = crate::host::serve::tests::warm_volume_certified(0);
    staged_over(warm, |mut stage| {
        let cap = Deadline::new(1 << 40).unwrap();
        let mut duties = step_duties(&stage, Some(policy_every(NEVER))).requesting(key(), cap);
        let (storage, store) = (stage.storage, stage.store.clone());
        let (mut accepted, mut left) = (false, Vec::<LeftByATurn>::new());
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                if left.last().is_some_and(|left| left.0 > 0) || left.len() > 64 {
                    return Some(Exit::Stopped);
                }
                set_clock(storage, &[Some(nanos(now))]);
                if !accepted {
                    if duties.open() == super::Open::Opened {
                        duties.deliver(&sealed(&record_of(&store), Kind::Transfer { target }, 1));
                    }
                    let exit = duties.turn(owner, now);
                    accepted = last_bound() == Some(Binding::Accept);
                    return exit;
                }
                let exit = match unread == Some(left.len() + 1) {
                    true => {
                        let step = TurnTime::Stepped(now + FAILED_STEP_US);
                        duties.turn_reading(owner, now, &mut || step)
                    }
                    false => duties.turn(owner, now),
                };
                let shown = owner.report_entry(now, &duties.observed());
                left.push((
                    super::roll_tests::starts(),
                    super::roll_tests::resumed_reason(),
                    shown.and_then(|entry| entry.exit).map(|exit| exit.status),
                ));
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        left
    })
}

/// An answer of the turn clock that is no reading starts no act (STEP-READING). The control's transfer starts its
/// machine on the first turn that holds its view. The same turn, answered a step inside the transfer's deadline,
/// starts nothing: no machine, no resume, and the owner's report shows the transfer received as it stood. The next
/// turn reads the clock and leaves what the control's starting turn left. An owner that took the step for a reading
/// would start the machine on it.
#[test]
fn an_accepted_transfer_inside_its_deadline_starts_no_machine_on_a_turn_with_no_reading() {
    use crate::failover::report::ExitStatus;
    let control = a_transfer_whose_view_came(None);
    let started = control.len();
    let starting = *control.last().expect("the control ran a turn");
    assert_eq!(starting.0, 1, "the control starts its machine: {control:?}");
    let unread = a_transfer_whose_view_came(Some(started));
    assert_eq!(
        unread[started - 1..],
        [(0, None, Some(ExitStatus::Received)), starting],
        "the turn with no reading, and the turn behind it: {unread:?}"
    );
    assert_eq!(unread[..started - 1], control[..started - 1]);
}

/// What the turn behind the one with no reading is given in [`a_restart_with_no_receipt`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Behind {
    /// The first restart of the batch, delivered again.
    TheSameRequest,
    /// A restart of a higher sequence that names another operation.
    AnotherRequest,
    /// No request, and the tenure's bound roll due.
    ADueRoll,
}

/// What [`a_restart_with_no_receipt`] read.
#[derive(Debug, PartialEq, Eq)]
struct Unreceived {
    /// Behind the turn whose clock gave no reading: the bindings the ledger gave, whether a restart stands
    /// accepted, the status the owner's report shows, and the answers the turn asked of the clock.
    unread: (
        Vec<Binding>,
        bool,
        Option<crate::failover::report::ExitStatus>,
        usize,
    ),
    /// Behind the next turn, whose clock reads: the bindings, whether a restart stands accepted, and the status.
    later: (
        Vec<Binding>,
        bool,
        Option<crate::failover::report::ExitStatus>,
    ),
    /// The kind of the machine the tenure started by its end.
    started: Option<crate::failover::planned::ExitKind>,
}

/// Duties that take requests and roll at the bound, on an opened tenure. One turn is delivered `batch` restarts,
/// each of its own operation and sequence, and gets no reading of the turn clock. The turn behind it reads the
/// clock and is given what `behind` says; with a roll due the tenure runs on until that roll's machine starts.
fn a_restart_with_no_receipt(batch: u8, behind: Behind) -> Unreceived {
    use super::capture::nanos;
    use super::capture_tests::policy_every;
    use super::step_tests::{NEVER, step_duties};
    use crate::failover::planned::Deadline;
    use crate::host::serve::loop_tests::staged_over;
    use crate::host::turns::TurnTime;
    use crate::storage::owner_fixture::set_clock;

    super::roll_tests::reset();
    bindings();
    let warm = crate::host::serve::tests::warm_volume_certified(0);
    staged_over(warm, |mut stage| {
        let cap = Deadline::new(1 << 40).unwrap();
        let mut duties = step_duties(&stage, Some(policy_every(NEVER)))
            .rolling(super::roll_tests::deadline(), 0)
            .requesting(key(), cap);
        let (storage, store) = (stage.storage, stage.store.clone());
        let (mut unread, mut later, mut turns) = (None, None, 0_u32);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let rolls = behind == Behind::ADueRoll && !duties.roll_active() && turns < 400;
                if later.is_some() && !rolls {
                    return Some(Exit::Stopped);
                }
                set_clock(storage, &[Some(nanos(now))]);
                if duties.open() != super::Open::Opened {
                    return duties.turn(owner, now);
                }
                let record = record_of(&store);
                let status =
                    |owner: &TestOwner<'_>, duties: &super::capture_tests::CaptureDuties<'_>| {
                        let shown = owner.report_entry(now, &duties.observed());
                        shown.and_then(|entry| entry.exit).map(|exit| exit.status)
                    };
                if unread.is_none() {
                    (1..=batch).for_each(|n| duties.deliver(&sealed(&record, Kind::Restart, n)));
                    let step = |_| TurnTime::Stepped(now + FAILED_STEP_US);
                    let (exit, answers) =
                        super::tests::turn_answered(&mut duties, owner, now, step);
                    let accepted = duties.restart_accepted();
                    let read = (bindings(), accepted, status(owner, &duties), answers.len());
                    unread = Some(read);
                    return exit;
                }
                turns += 1;
                match behind {
                    Behind::TheSameRequest if turns == 1 => {
                        duties.deliver(&sealed(&record, Kind::Restart, 1));
                    }
                    Behind::AnotherRequest if turns == 1 => {
                        duties.deliver(&sealed(&record, Kind::Restart, batch + 1));
                    }
                    Behind::ADueRoll => duties.roll_due = true,
                    _ => {}
                }
                let exit = duties.turn(owner, now);
                if turns == 1 {
                    let accepted = duties.restart_accepted();
                    later = Some((bindings(), accepted, status(owner, &duties)));
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        Unreceived {
            unread: unread.expect("the open reached `Opened`"),
            later: later.expect("a turn behind the one with no reading"),
            started: super::roll_tests::started_kind(),
        }
    })
}

/// A request's receipt comes ahead of the ledger (STEP-READING): a restart that the ledger would accept, on a turn
/// whose clock gives its receipt no reading, is not received and not committed. The ledger binds nothing, no
/// restart stands accepted, the owner's report shows no exit, and the turn asked the clock once for each restart
/// of its batch. The next turn reads the clock: the same restart is an acceptance, and so is a restart of another
/// operation and a higher sequence, each received at that turn. An owner that committed the request to the ledger
/// ahead of its receipt would hold an operation that nothing resumes: it would bind the same restart as a repeat
/// and refuse the other one as busy.
#[test]
fn a_request_whose_receipt_gets_no_reading_is_not_received_and_leaves_the_ledger_as_it_stood() {
    use crate::failover::report::ExitStatus;
    for (batch, behind) in [
        (1, Behind::TheSameRequest),
        (1, Behind::AnotherRequest),
        (2, Behind::TheSameRequest),
        (2, Behind::AnotherRequest),
    ] {
        let read = a_restart_with_no_receipt(batch, behind);
        assert_eq!(
            (&read.unread, read.started),
            (&(Vec::new(), false, None, usize::from(batch)), None),
            "the turn with no reading, under a batch of {batch} and {behind:?}"
        );
        assert_eq!(
            read.later,
            (vec![Binding::Accept], true, Some(ExitStatus::Received)),
            "the turn behind it, under a batch of {batch} and {behind:?}"
        );
    }
}

/// A request that got no receipt leaves the ledger free for the tenure's roll: with that roll due on the turns
/// behind the one with no reading, its machine starts. An owner that committed the request to the ledger ahead of
/// its receipt would refuse its own roll for the rest of the tenure.
#[test]
fn a_due_roll_starts_behind_a_request_whose_receipt_got_no_reading() {
    let read = a_restart_with_no_receipt(1, Behind::ADueRoll);
    assert_eq!(read.unread, (Vec::new(), false, None, 1));
    assert!(
        matches!(
            read.started,
            Some(crate::failover::planned::ExitKind::Roll { .. })
        ),
        "the roll's machine started: {read:?}"
    );
}

fn an_exit_whose_log_goes_on(
    (asks, meets): (Asks, Meets),
    (behind, lets): (u64, u64),
    looks: impl Fn(&TestOwner<'_>, &mut TestDuties<'_>) + 'static,
) -> Met {
    let (next, admits) = admission_tests::awaited_until();
    let gap = Gap {
        met: crate::storage::warm_sim::region() / 2,
        behind,
        lets,
        admits: Box::new(move |owner, duties| {
            looks(owner, duties);
            admits();
        }),
    };
    an_exit_that_meets_under(asks, meets, Some(next), 0, Some(gap))
}

fn kept_reach() -> u64 {
    let half = crate::storage::warm_sim::region() / 2;
    2 * half - half / 2
}

fn passes_beside(asks: Asks, meets: Meets, behind: u64) -> (u64, u64) {
    let region = crate::storage::warm_sim::region();
    let met = an_exit_whose_log_goes_on((asks, meets), (behind, region), |_, _| {});
    assert!(met.started.is_some(), "{asks:?} at {behind}: {met:?}");
    met.passes
}

#[test]
fn an_exit_that_dropped_a_pass_runs_none_where_the_log_passed_half_its_region_behind_the_drop() {
    let past_half = crate::storage::warm_sim::region() / 2 + 1;
    let ran = [
        (Asks::Restart, Meets::Between, past_half),
        (Asks::Restart, Meets::Between, kept_reach()),
        (Asks::Roll, Meets::Between, past_half),
        (Asks::Roll, Meets::Between, kept_reach()),
        (Asks::Transfer, Meets::Between, past_half),
    ]
    .map(|(asks, meets, behind)| passes_beside(asks, meets, behind));
    assert_eq!(
        ran,
        [(1, 1); 5],
        "the checkpoint for which an exit dropped a pass stands for it one block past half of the region and at \
         three quarters, and for a transfer over a block that enters beside the drop"
    );
}

#[test]
fn an_exit_that_dropped_a_pass_runs_one_where_the_log_left_under_a_quarter_of_its_region() {
    let ran = [Asks::Restart, Asks::Roll]
        .map(|asks| passes_beside(asks, Meets::Between, kept_reach() + 1));
    assert_eq!(ran, [(2, 1), (2, 1)]);
}

#[test]
fn a_kept_checkpoint_stands_only_while_the_view_and_the_read_name_it() {
    let half = crate::storage::warm_sim::region() / 2;
    let seen = Rc::new(Cell::new(None));
    let probe = Rc::clone(&seen);
    let met = an_exit_whose_log_goes_on(
        (Asks::Restart, Meets::Between),
        (half + 1, 2 * half),
        move |owner, duties| {
            let view = *duties
                .read
                .as_ref()
                .expect("the tenure holds its record")
                .value();
            let kept = (false, Some(view.cut));
            let named = duties.stands_apart(owner, &view, kept);
            let later = ShardRecord {
                cut: view.cut + 1,
                ..view
            };
            let renamed = duties.stands_apart(owner, &later, kept);
            let read = duties.read.take();
            let unread = duties.stands_apart(owner, &view, kept);
            duties.read = read;
            let other = duties.stands_apart(owner, &view, (false, Some(view.cut - 1)));
            probe.set(Some(
                [named, renamed, unread, other].map(|stands| stands == Ok(true)),
            ));
        },
    );
    assert_eq!(
        seen.get(),
        Some([true, false, false, false]),
        "named by both, a view of a later cut, no read, and the cut of an earlier checkpoint: {met:?}"
    );
}

/// A request accepted while a due roll waits for its admission takes over the tenure's exit with the checkpoint for
/// which the roll dropped the pass: it starts over that checkpoint up to three quarters of the region, and runs a
/// pass of its own one block past them. An accepted restart starts no elective pass (`Duties::restart_accepted`);
/// beside an accepted transfer one starts while the log goes on, and the transfer drops it as well.
#[test]
fn a_request_accepted_behind_a_due_roll_s_drop_starts_over_the_checkpoint_the_roll_kept() {
    use crate::failover::planned::ExitKind;
    let region = crate::storage::warm_sim::region();
    let behind_the_roll = |request: fn(&ShardRecord) -> Vec<u8>, behind: u64| {
        let kept = Rc::new(Cell::new(None));
        let probe = Rc::clone(&kept);
        let looks = move |_: &TestOwner<'_>, duties: &mut TestDuties<'_>| {
            if probe.get().is_none() {
                let record = *(duties.read.as_ref())
                    .expect("the tenure holds its record")
                    .value();
                let waits = duties.roll_waits_over(record.cut);
                duties.deliver(&request(&record));
                probe.set(Some(waits));
            }
        };
        let met = an_exit_whose_log_goes_on((Asks::Roll, Meets::Between), (behind, region), looks);
        assert_eq!(
            kept.get(),
            Some(true),
            "premise: the roll kept its cut and waits: {met:?}"
        );
        (met.started, met.passes)
    };
    let half = region / 2;
    let ran = [
        behind_the_roll(restart_request, half + 1),
        behind_the_roll(restart_request, kept_reach()),
        behind_the_roll(transfer_request, kept_reach()),
        behind_the_roll(restart_request, kept_reach() + 1),
    ];
    let restart = Some(ExitKind::Restart);
    let transfer = Some(ExitKind::Transfer {
        target: crate::failover::takeover::tests::c_host(),
    });
    assert_eq!(
        ran,
        [
            (restart, (1, 1)),
            (restart, (1, 1)),
            (transfer, (1, 2)),
            (restart, (2, 1)),
        ],
        "the wrong form ends the roll's kept cut at the request's acceptance, and the request runs the pass that the \
         roll dropped"
    );
}
