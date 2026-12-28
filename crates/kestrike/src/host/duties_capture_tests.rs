use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::Ordering;

use super::capture::{ADMIT_ARENA, ADMIT_SIDE_LIST, Pass, STALE_EPOCH, Unit};
use super::tests::{
    Filling, fill_bytes_until, fill_step, log_open, periods, records, rewrite, unnamed_volume,
};
use super::view_tests::{Events, Listing};
use super::{CaptureRefusal, Duties, Open, Uncaptured};
use crate::failover::fresh::tests as fresh_tests;
pub(super) use crate::failover::fresh::tests::shard_now as shard_record;
use crate::failover::records::{
    Ancestry, Host, NamedCheckpoint, ShardRecord, Suffix, VolumeRecord,
};
use crate::failover::report::Gauge;
use crate::host::duties::tests::TEST_VIEW_US as VIEW_US;
use crate::host::lane::tests::{Locked, bounds, landed, locked_client};
use crate::host::lane::{Lane, Plane};
use crate::host::recover_tests::own_holds;
use crate::host::serve::Custody;
use crate::host::serve::loop_tests::{
    REFUSED, Rounds, Stage, TRUSTED, TestOwner, staged_fresh, staged_fresh_on,
    staged_fresh_reading, staged_over, staged_over_on, staged_reading_on,
};
use crate::host::serve::tests::warm_volume_certified;
use crate::host::serve::tests::{content, restart_short_of_live};
use crate::host::{Exit, HostGate, Rerun};
use crate::net::{Outcome as Fetched, RequestId, SessionState};
use crate::storage::PARK_RECOVERY;
use crate::storage::WorkBudget;
use crate::storage::checkpoint::{
    Checkpoint, PossiblyNamed, StagedCheckpoint, UNIT_LEN, WriteRefused,
};
use crate::storage::device::sim::{Media, SimControl};
use crate::storage::gate_fixture::Control;
use crate::storage::owner_fixture::reserve_at;
use crate::storage::owner_fixture::{
    Commit, Holders, clock_width, held_pair, held_units, pair_verdicts, set_clock,
};
use crate::storage::owner_fixture::{residents, units_free};
use crate::storage::page_coverage::Interval;
use crate::storage::portable::recovery::Withheld;
use crate::storage::portable::{ClockContractFailure, ClockReason, Reading, Trust, Untrusted};
use crate::storage::store::sim::Arm;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store::{Client, Key, StoreError};
use crate::storage::store::{Item, Outcome, Refusal, Store, Unavailable, Write};
use crate::storage::store_tests::{SPARE, shard};
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume_fixture::{ample_io, matching, writes};
use crate::storage::warm_sim::layout;
use crate::storage::warm_sim::object_key;
use crate::storage::warm_sim::{
    CAPS, KEPT_PAIRS_ALONE, REFUSE_ABSENT, REPLAY_PLANT, RETAIN_ABSENT, ReplayPlant,
    sequence_storage, storage, wide_storage,
};
use crate::storage::warm_sim::{
    SuffixRecord, block_records_at, checkpoint_entries, expiry_of, range_records,
};
use crate::storage::warm_sim::{
    block_unit, caller_never_maintains, live_only_insert, mark_drained, region, shard_store_with,
    suffix_block, tenure_replacing,
};
use crate::storage::{
    AllocationId, CacheVersion, CaptureConfig, CapturePolicy, Crc32c, Decision, EXTENT_PAYLOAD,
    EngineBudget, ExtentLocator, FillPublishError, FillReserveError, IO_UNIT, LayoutError,
    LoadCause, LoadRefusal, LookupError, MetadataOutcome, PoolKind, Readiness, ReceiveError,
    ServiceReport, SlotIndex, SlotState, Storage, WritableFill,
};

pub(super) type CaptureDuties<'w> = Duties<'w, Shared, MemLog, TestPlatform>;

fn policy() -> CapturePolicy {
    policy_every(1_000_000)
}

pub(super) fn policy_every(time_ceiling_ns: u64) -> CapturePolicy {
    policy_bounded(time_ceiling_ns, 1 << 12)
}

/// [`policy_every`] whose starts admit at most `slot_bound` storage slots.
pub(crate) fn policy_bounded(time_ceiling_ns: u64, slot_bound: usize) -> CapturePolicy {
    policy_sized(time_ceiling_ns, (1 << 12, slot_bound), 1 << 12)
}

/// [`policy_bounded`] whose passes checkpoint at most `n_max` members and whose side list holds `q_cap` entries.
pub(super) fn policy_sized(
    time_ceiling_ns: u64,
    (n_max, slot_bound): (usize, usize),
    q_cap: usize,
) -> CapturePolicy {
    let config = CaptureConfig {
        n_max,
        slot_bound,
        byte_trigger: u64::MAX,
        time_ceiling_ns,
        paced_unit_ns: 100_000,
        fast_unit_ns: 100_000,
        decision_ns: 1,
        max_removals_per_second: 1,
        q_cap,
        extent_words: 1 << 12,
    };
    CapturePolicy::new(config, 0, &mut EngineBudget::unlimited()).unwrap()
}

fn policy_run(run_units: u32) -> CapturePolicy {
    policy().in_runs(run_units).unwrap()
}

fn capture_duties<'w>(stage: &Stage<'w>) -> CaptureDuties<'w> {
    capture_duties_under(stage, policy())
}

pub(super) fn capture_duties_under<'w>(
    stage: &Stage<'w>,
    policy: CapturePolicy,
) -> CaptureDuties<'w> {
    capturing_over(stage, policy).unwrap()
}

/// Duties over an inline lane on `stage`'s store and storage, and their [`Duties::capturing`] of `policy`.
fn capturing_over<'w>(
    stage: &Stage<'w>,
    policy: CapturePolicy,
) -> Result<CaptureDuties<'w>, Box<Uncaptured<'w, Shared, MemLog, TestPlatform>>> {
    let client = Client::open(stage.store.clone(), MemLog::default()).unwrap();
    Duties::new(
        (
            &HostGate::qualified(),
            crate::failover::reconcile::StandbyGate::qualified(),
        ),
        Lane::inline(client, stage.storage),
        records(),
        None,
        bounds(),
        periods(),
    )
    .capturing(policy, EngineBudget::unlimited())
}

/// A fresh acquisition's store whose volume record's layout maps the attached volume's metadata prefix.
pub(super) fn fresh_store() -> Shared {
    let volume = VolumeRecord {
        layout: layout(),
        ..fresh_tests::volume_record()
    };
    fresh_tests::store(fresh_tests::shard_record(0), volume)
}

/// Replaces the shard record with `change` applied, as another writer of the record would.
fn replaced_record(
    store: &Shared,
    change: impl FnOnce(&mut crate::failover::records::ShardRecord),
) {
    let mut client = Client::open(store.clone(), MemLog::default()).unwrap();
    let read = client.read(Key::Shard(shard())).unwrap();
    let mut next = *read.value();
    change(&mut next);
    client.replace(&read, next).unwrap();
}

pub(super) fn published(duties: &CaptureDuties<'_>) -> u64 {
    duties
        .capture
        .as_ref()
        .map_or(0, |capture| capture.published)
}

pub(crate) fn change_behind<'w>(
    duties: &CaptureDuties<'w>,
    owner: &mut TestOwner<'w>,
    changed: &mut u64,
) {
    let capture = duties.capture.as_ref().unwrap();
    if capture.published > *changed && *changed < 3 && matches!(capture.pass, Pass::Idle) {
        let mut budget = WorkBudget::new(1 << 20);
        let invalidated = owner.invalidate(&object_key(4 - *changed as u8), 4, &mut budget);
        let removed = invalidated.map(|invalidation| invalidation.removed.is_some());
        assert_eq!(removed, Ok(true), "the warm object is resident");
        *changed += 1;
    }
}

/// Returns true when every record in the open suffix log lies below the shard's published cut.
pub(super) fn cut_covers_the_log(store: &Shared, storage: &Storage<TestPlatform>) -> bool {
    let cut = shard_record(store).cut;
    (storage.with_suffix(|log| log.empty_from(cut))).unwrap_or(false)
}

pub(crate) fn owe_each_slot(duties: &mut CaptureDuties<'_>) {
    let capture = duties.capture.as_mut().unwrap();
    if capture.published < u64::from(layout().slots) && matches!(capture.pass, Pass::Idle) {
        capture.publish_due = true;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SlotPass {
    Idle,
    Running,
    /// The pass took a stage of `units` units for slot `slot` at its first unit write.
    Given {
        slot: u32,
        units: u32,
    },
    /// `Proved` identifies `Pass::Proving`; its flag holds the result of `staged.verified()`.
    Proved(bool),
}

/// When `duties.possible` is `Set::Here` and the pass is at `Unit::Write(0)` with `retries == 0`,
/// `give = Some(units)` replaces the staged checkpoint with `units` units for the same slot. Each unit is a copy of
/// the pass's unit 0 with the copy's zero-based index encoded in its final four bytes in little-endian order.
pub(crate) fn slot_pass<'a, S, L, D, T>(
    duties: &mut Duties<'_, S, L, TestPlatform>,
    owner: &crate::net::Owner<'_, 'a, '_, TestPlatform, D, T>,
    give: Option<u32>,
) -> SlotPass
where
    S: crate::storage::store::Store,
    L: crate::storage::store::WatermarkLog,
    D: crate::storage::Disk,
    T: crate::net::Datagrams<'a>,
{
    let here = matches!(duties.possible, super::Set::Here(_));
    let Some(capture) = duties.capture.as_ref() else {
        return SlotPass::Idle;
    };
    let (named, first, units) = match (&capture.pass, give) {
        (Pass::Idle, _) => return SlotPass::Idle,
        (Pass::Proving { staged, .. }, _) => return SlotPass::Proved(staged.verified()),
        (
            Pass::Writing {
                staged,
                unit: Unit::Write(0),
                retries: 0,
                ..
            },
            Some(units),
        ) if here => (staged.named(), staged.units()[0].clone(), units),
        _ => return SlotPass::Running,
    };
    let whole = (0..units).map(|at| {
        let mut unit = first.clone();
        unit[UNIT_LEN - 4..].copy_from_slice(&at.to_le_bytes());
        unit
    });
    let tenure = (owner.tenure().shard(), owner.tenure().get());
    let checkpoint = Checkpoint {
        shard: tenure.0,
        session: tenure.1,
        capture: named.capture,
    };
    let mut set = PossiblyNamed::new(tenure, *duties.here().layout(), None);
    let given = StagedCheckpoint::reserved_at(&mut set, checkpoint, named.slot, whole.collect());
    duties.returned(set);
    if let Some(Pass::Writing { staged, .. }) = duties.capture.as_mut().map(|c| &mut c.pass) {
        *staged = given;
    }
    SlotPass::Given {
        slot: named.slot,
        units,
    }
}

/// The bytes the warm volume's suffix and the tenure's fills leave for object `n`: the predecessor's suffix replaced
/// object 2.
pub(crate) fn replaced(n: u8) -> Vec<u8> {
    let mut bytes = content(n, n);
    if n == 2 {
        bytes[4..].fill(0xee);
    }
    bytes
}

/// The outcome and the bytes of a GET of each of `keys` after a restart over `volume`.
fn served_after_restart(volume: (Shared, Media), keys: &[u8]) -> Vec<(u8, Fetched, Vec<u8>)> {
    served_after_restart_on(volume, own_holds(), || storage(1), keys)
}

/// [`served_after_restart`] over the reservation table `registry` and the storage `make` builds.
pub(crate) fn served_after_restart_on(
    volume: (Shared, Media),
    registry: Control,
    make: fn() -> Storage<TestPlatform>,
    keys: &[u8],
) -> Vec<(u8, Fetched, Vec<u8>)> {
    staged_over_on(volume, registry, make, |mut stage| {
        gets_over(&mut stage, keys, || ()).0
    })
}

/// GETs of `keys` in order, each sent once the client's session is active and the GET before it ended.
pub(super) struct GetRun<'k> {
    keys: &'k [u8],
    sent: Option<(u8, RequestId, Vec<u8>)>,
    pub(super) done: Vec<(u8, Fetched, Vec<u8>)>,
}

impl<'k> GetRun<'k> {
    pub(super) fn new(keys: &'k [u8]) -> Self {
        Self {
            keys,
            sent: None,
            done: Vec::with_capacity(keys.len()),
        }
    }

    /// One round of the stage's script: sends the next GET or collects the one in flight, and reads true once every
    /// GET ended.
    pub(super) fn turn(&mut self, rounds: &Rounds<'_>) -> bool {
        let active = rounds.client.borrow().state() == SessionState::Active;
        if active && self.sent.is_none() && self.done.len() < self.keys.len() {
            let n = self.keys[self.done.len()];
            self.sent = Some((n, rounds.get(n), Vec::new()));
        }
        if let Some((n, id, bytes)) = self.sent.as_mut()
            && let Some(outcome) = rounds.fetched(*id, bytes)
        {
            self.done.push((*n, outcome, std::mem::take(bytes)));
            self.sent = None;
        }
        self.done.len() == self.keys.len()
    }
}

/// The kind of `pass` and of its unit command, for the per-turn transition check.
fn step_of(pass: &Pass) -> (u8, Option<Unit>) {
    match pass {
        Pass::Idle => (0, None),
        Pass::Walking { .. } => (1, None),
        Pass::Walked { .. } => (2, None),
        Pass::Encoding { .. } => (3, None),
        Pass::Writing { unit, .. } => (4, Some(*unit)),
        Pass::Proving { .. } => (5, None),
        Pass::Publishing { .. } => (6, None),
        Pass::Finishing { .. } => (7, None),
    }
}

/// Whether a turn may move the pass from `from` to `to`: no move, or one edge of the pass or of its unit commands.
fn one_transition(from: (u8, Option<Unit>), to: (u8, Option<Unit>)) -> bool {
    let unit = |unit: Option<Unit>| match unit {
        Some(Unit::Write(at)) => (0, at, at),
        Some(Unit::Written(at)) => (1, at, at),
        Some(Unit::Read(at, end)) => (2, at, end),
        Some(Unit::Reading(at, end)) => (3, at, end),
        Some(Unit::Rewrite(at, end)) => (4, at, end),
        Some(Unit::Rewritten(at, end)) => (5, at, end),
        None => (0, 0, 0),
    };
    match (from, to) {
        _ if from == to => true,
        ((4, a), (4, b)) => {
            let ((a, at, end), (b, bt, _)) = (unit(a), unit(b));
            (b == a + 1 && at == bt) || (a == 3 && b == 0 && bt == end)
        }
        ((4, _), (5, _)) | ((5, _), (6, _)) | ((6, _), (7, _)) => true,
        ((7, _), (0, _)) | ((0, _), (1, _)) | ((1, _), (2, _)) | ((2, _), (3, _)) => true,
        ((3, _), (4, Some(Unit::Write(0)))) => true,
        _ => false,
    }
}

/// VerifiedBeforePublish: a `Live` tenure with fills publishes a checkpoint for its own session at a cut above the
/// record's, each turn moving the pass by at most one transition. The FILL of object 9 and the INVALIDATE of object
/// 4 land before the first Publish and the FILL of 10 and the INVALIDATE of 3 after it; the cut may precede all
/// four, so the suffix replays the changes above it. A restart then serves exactly what the tenure acknowledged:
/// objects 3 and 4 miss, and the others serve from the cut or the suffix.
#[test]
fn a_tenure_with_fills_publishes_a_checkpoint_and_a_restart_loads_the_cut_plus_the_suffix() {
    let (volume, named, session) = staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = capture_duties(&stage);
        let storage = stage.storage;
        let cut_before = shard_record(&stage.store).cut;
        let mut filling: Filling<'_> = None;
        let (mut before, mut after) = (None, None);
        let (mut removed_before, mut removed_after) = (None, None);
        let mut session = 0;
        let mut steps = vec![step_of(&Pass::Idle)];
        let ended = std::cell::Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                session = owner.tenure().get();
                let mut budget = WorkBudget::new(1 << 20);
                if duties.open == Open::Opened && before.is_none() {
                    assert!(log_open(storage));
                    before = fill_step(owner, storage, &mut filling, 9);
                }
                if before.is_some() && removed_before.is_none() {
                    assert_eq!(published(&duties), 0);
                    removed_before = Some(owner.invalidate(&object_key(4), 4, &mut budget).is_ok());
                }
                if published(&duties) == 1 && after.is_none() {
                    after = fill_step(owner, storage, &mut filling, 10);
                }
                if after.is_some() && removed_after.is_none() {
                    removed_after = Some(owner.invalidate(&object_key(3), 4, &mut budget).is_ok());
                }
                steps.push(step_of(&duties.capture.as_ref().unwrap().pass));
                let idle = storage.with_suffix(|log| log.idle()).unwrap_or(false);
                ended.set(removed_after.is_some() && idle);
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!((before, after), (Some(Ok(())), Some(Ok(()))));
        assert_eq!((removed_before, removed_after), (Some(true), Some(true)));
        for turn in steps.windows(2) {
            assert!(one_transition(turn[0], turn[1]), "{turn:?}");
        }
        let capture = duties.capture.as_ref().unwrap();
        assert_eq!((capture.refused, capture.abandoned), (0, 0));
        let record = shard_record(&stage.store);
        assert!(record.cut > cut_before, "the Publish wrote the pass's cut");
        let named = record.checkpoint.expect("the Publish named a checkpoint");
        ((stage.store.clone(), stage.media.clone()), named, session)
    });
    assert_eq!(named.session, session, "the checkpoint is this tenure's");
    let served = served_after_restart(volume, &[1, 2, 3, 4, 9, 10]);
    let expected: Vec<(u8, Fetched, Vec<u8>)> = [1, 2, 3, 4, 9, 10]
        .into_iter()
        .map(|n| match n {
            3 | 4 => (n, Fetched::Missing, Vec::new()),
            _ => (n, Fetched::Complete, replaced(n)),
        })
        .collect();
    assert_eq!(served, expected);
}

/// What [`fill_then_publish`] saw: the FILL's outcome, its slot, the units its entry holds and the portable pair its
/// slot stores, the publications the volume made with no portable pair, the tenure's Publishes and those after the
/// FILL, and the store, media and reservation table the tenure left.
struct Filled {
    fill: Option<Result<(), FillPublishError>>,
    slot: Option<usize>,
    units: Option<(u64, u32)>,
    pair: Option<(u64, u32)>,
    absent: u64,
    published: u64,
    published_after: u64,
    /// The name of the thread that ran each encode, in the order the passes adopted their terminals.
    encoded_on: Vec<Option<String>>,
    volume: (Shared, Media),
    registry: Control,
}

/// Where [`fill_then_publish`] leaves its FILL when the tenure stops.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Lands {
    /// The tenure ends when at least one pass has published after the FILL, the pass is idle, and the published cut
    /// covers the open suffix log.
    Cut,
    /// As `Cut`, in a cold tenure, whose record names no checkpoint: the FILL can commit unrecorded while the first
    /// pass is in flight, which releases that pass, so one pass may end abandoned before the cut that holds the FILL
    /// publishes.
    ColdCut,
    /// In the suffix over the tenure's own checkpoint: the FILL goes out after the tenure's first
    /// Publish, and the tenure stops once the suffix is idle with no Publish after the FILL. The INSERT's durable
    /// block may stand at or above the certified end, where a load replays it all the same.
    Suffix,
    /// As `Suffix`, with an INVALIDATE of the FILL's key after it, so the suffix records the insert and its removal.
    SuffixThenRemoval,
    /// In the suffix over the checkpoint the tenure loaded: the FILL goes out once the open reached
    /// `Opened`, and the tenure stops once the suffix is idle, before any Publish. The INSERT's durable block may
    /// stand at or above the certified end, where a load replays it all the same.
    SuffixOverLoaded,
    /// After a successful FILL, `Certified` calls `flush_due(u64::MAX)` each turn to seal the open block, and the
    /// tenure stops once the log is idle and its recorded certified end lies above its start and equals its durable
    /// prefix. A refused FILL stops the tenure.
    Certified,
    /// Nowhere: the FILL goes out once the open reached `Opened`, its payload reaches the device, and the tenure
    /// stops before the FILL publishes, as a crash between the payload write and the publication stops it. The
    /// suffix records no insert of the FILL, and no Publish follows it.
    Unpublished,
}

/// A capturing `Live` tenure over `stage` under `policy` FILLs object `n` with `payload` where `lands` places it,
/// with the volume's clock provider reading untrusted from that FILL on when `untrusted`.
fn fill_then_publish(
    stage: &mut Stage<'_>,
    (n, payload, untrusted): (u8, &[u8], bool),
    policy: CapturePolicy,
    lands: Lands,
) -> Filled {
    fill_then_publish_until(stage, (n, payload, untrusted), u64::MAX, (policy, lands))
}

/// [`fill_then_publish`] whose FILL publishes with a live deadline of `expires_at_ticks` monotonic nanoseconds.
fn fill_then_publish_until(
    stage: &mut Stage<'_>,
    (n, payload, untrusted): (u8, &[u8], bool),
    expires_at_ticks: u64,
    (policy, lands): (CapturePolicy, Lands),
) -> Filled {
    let mut duties = capture_duties_under(stage, policy);
    let storage = stage.storage;
    let store = stage.store.clone();
    let script = stage.clock.clone();
    let mut filling: Filling<'_> = None;
    let (mut fill, mut id, mut published_at, mut removed) = (None, None, 0, None);
    let mut written = false;
    let mut absent = 0;
    let mut encoded_on = Vec::new();
    let ended = Cell::new(false);
    let opened = matches!(
        lands,
        Lands::Cut
            | Lands::ColdCut
            | Lands::SuffixOverLoaded
            | Lands::Certified
            | Lands::Unpublished
    );
    let (served, _) = stage.serve_until(
        |_, _, stop| {
            if ended.get() {
                stop.store(true, Ordering::Release);
            }
        },
        |owner, now| {
            let encoding = |duties: &CaptureDuties<'_>| {
                matches!(duties.capture.as_ref().unwrap().pass, Pass::Encoding { .. })
            };
            let was_encoding = encoding(&duties);
            let exit = duties.turn(owner, now);
            let record = shard_record(&store);
            let another = crate::storage::checkpoint::inherited(&record, owner.tenure().get());
            assert!(
                !(owner.lends_ahead() && another),
                "a volume lends ahead only under a shard record that names nothing of another tenure"
            );
            let stored = crate::storage::checkpoint::certain_end(&record, owner.tenure().get());
            assert!(
                owner.certified_to() <= stored,
                "the volume's certain end {} stands above the stored record's {stored}",
                owner.certified_to()
            );
            if was_encoding && !encoding(&duties) {
                encoded_on.push(duties.capture.as_ref().unwrap().encoded_on.clone());
            }
            let due = opened || published(&duties) >= 1;
            if duties.open == Open::Opened && due && fill.is_none() && !written {
                if untrusted && filling.is_none() {
                    script.queue(&[Reading {
                        trust: Trust::Untrusted(Untrusted::Unknown),
                        ..TRUSTED
                    }]);
                }
                id = filling.as_ref().map(|(fill, _)| fill.id()).or(id);
                written = lands == Lands::Unpublished
                    && (filling.as_ref())
                        .is_some_and(|(fill, _)| owner.fill_progress(fill).is_ready());
                if !written {
                    fill = fill_bytes_until(
                        owner,
                        storage,
                        &mut filling,
                        (n, payload),
                        expires_at_ticks,
                    );
                }
                published_at = published(&duties);
            }
            if lands == Lands::SuffixThenRemoval && fill.is_some() && removed.is_none() {
                let mut budget = WorkBudget::new(1 << 20);
                removed = Some(owner.invalidate(&object_key(n), 4, &mut budget).is_ok());
            }
            if lands == Lands::Certified && fill == Some(Ok(())) {
                (storage.with_suffix(|log| log.flush_due(u64::MAX))).expect("a live suffix");
            }
            absent = owner.volume_report().clock.absent.total();
            let idle = storage.with_suffix(|log| log.idle()).unwrap_or(false);
            let pass_idle = matches!(duties.capture.as_ref().unwrap().pass, Pass::Idle);
            let after = published(&duties) - published_at;
            let done = match lands {
                Lands::Cut | Lands::ColdCut => {
                    after >= 1 && pass_idle && cut_covers_the_log(&store, storage)
                }
                Lands::Suffix | Lands::SuffixOverLoaded => true,
                Lands::SuffixThenRemoval => removed.is_some(),
                Lands::Unpublished => written,
                Lands::Certified => {
                    matches!(fill, Some(Err(_)))
                        || (storage.with_suffix(|log| {
                            let recorded = log.recorded();
                            recorded.certified > recorded.start
                                && recorded.certified == log.durable()
                        }))
                        .unwrap_or(false)
                }
            };
            ended.set((fill.is_some() || written) && done && idle);
            exit
        },
    );
    assert_eq!(served.exit, Exit::Stopped);
    assert_ne!(
        removed,
        Some(false),
        "the INVALIDATE removed the FILL's object"
    );
    let capture = duties.capture.as_ref().unwrap();
    // A FILL that commits while the cold tenure's pass is in flight releases the pass, which ends abandoned, and a
    // later pass publishes the cut that holds it. The abandoned pass's slot stays quarantined after its unit writes,
    // so one later start can find no free slot and wait a view period. A warm tenure records the FILL in its suffix,
    // so no pass of it ends abandoned.
    let raced = u64::from(lands == Lands::ColdCut);
    assert!(
        capture.abandoned <= raced && capture.refused <= capture.abandoned,
        "{} passes ended abandoned and {} starts were refused",
        capture.abandoned,
        capture.refused
    );
    let held = removed.is_none() && (fill == Some(Ok(())) || written);
    let units = held.then(|| held_units(storage, id.expect("the FILL reserved")));
    let pair = (held && fill.is_some())
        .then(|| held_pair(storage, id.expect("the FILL reserved").slot_index()));
    Filled {
        fill,
        slot: id.map(|id| id.slot_index()),
        units,
        pair,
        absent,
        published: published(&duties),
        published_after: published(&duties) - published_at,
        encoded_on,
        volume: (stage.store.clone(), stage.media.clone()),
        registry: stage.registry.clone(),
    }
}

/// The warm load's refusal of an entry the installer cannot restore.
const UNRESTORABLE: MetadataOutcome = MetadataOutcome::Unloadable(LoadRefusal::Unrestorable);

/// The objects a restart over the warm fixture serves after object 9's FILL with `payload`, and the outcome each
/// GET expects: objects 1 to 4 from the predecessor's cut and suffix, and object 9 when `nine` holds.
fn served_after_the_fill(nine: Option<&[u8]>) -> Vec<(u8, Fetched, Vec<u8>)> {
    (1..=4)
        .map(|n| (n, Fetched::Complete, replaced(n)))
        .chain([match nine {
            Some(bytes) => (9, Fetched::Complete, bytes.to_vec()),
            None => (9, Fetched::Missing, Vec::new()),
        }])
        .collect()
}

/// An entry with no portable pair in the tenure's own cut restarts as a miss. A FILL published while the volume's
/// clock provider reads untrusted binds `PortableExpiry::ABSENT` (`Volume::portable_expiry`), the pair of a
/// live-only binding; the capture walk copies it into the next cut. The restart, under a trusted reading, omits it
/// as it omits an expired entry (`warm::convert`), reaches `Live` and serves a miss for object 9 and its hits for
/// objects 1 to 4. Control: the same history under a trusted reading restarts and serves object 9.
#[test]
fn a_fill_with_no_portable_pair_in_the_cut_restarts_as_a_miss() {
    for untrusted in [false, true] {
        let filled = staged_over(warm_volume_certified(0), |mut stage| {
            fill_then_publish(
                &mut stage,
                (9, &content(9, 9), untrusted),
                policy(),
                Lands::Cut,
            )
        });
        assert_eq!(filled.fill, Some(Ok(())), "untrusted {untrusted}");
        assert_eq!(
            filled.absent,
            u64::from(untrusted),
            "the FILL's absent pairs"
        );
        let nine = content(9, 9);
        let served = served_after_restart(filled.volume, &[1, 2, 3, 4, 9]);
        assert_eq!(
            served,
            served_after_the_fill((!untrusted).then_some(&nine[..]))
        );
    }
}

#[test]
fn a_warm_open_over_a_lower_root_of_another_id_publishes_and_restarts_warm_and_then_cold_on_shared_reach()
 {
    use crate::storage::volume_fixture::root_formats;
    use crate::storage::{FormatId, Slot};
    const LOWER: FormatId = FormatId([0x5c; 16]);
    let (store, media) = warm_volume_certified(0);
    let reach = shard_record(&store).reach;
    assert_eq!(reach, crate::failover::records::Reach::Shared, "premise");
    let [Some(id), Some(in_b)] = root_formats(&media, 4096) else {
        panic!("premise: both nominal slots hold a root");
    };
    assert!(in_b == id && id != LOWER, "premise: one format ID");
    crate::storage::place_lower_root(&media, LOWER, Slot::A);
    let root_slots = |media: &Media| media.borrow()[..2 * IO_UNIT].to_vec();
    let planted = root_slots(&media);
    let nine = content(9, 9);
    let filled = staged_over((store, media), |mut stage| {
        let owner = stage.owner.as_ref().expect("the warm tenure's owner");
        assert!(
            owner.recovery_report().warm.installed > 0,
            "the open over the two format IDs is warm"
        );
        assert_eq!(
            owner.volume_format_id(),
            Some(LOWER),
            "the warm open reports slot A's ID"
        );
        fill_then_publish(&mut stage, (9, &nine, false), policy(), Lands::Cut)
    });
    assert_eq!(filled.fill, Some(Ok(())));
    assert!(
        filled.published_after >= 1,
        "the warm tenure's cut holds object 9"
    );
    let (store, media) = filled.volume.clone();
    assert!(
        root_slots(&media) == planted,
        "the warm tenure and its publication write no root slot"
    );
    let warm = served_after_restart(filled.volume, &[1, 2, 3, 4, 9]);
    assert_eq!(warm, served_after_the_fill(Some(&nine[..])));
    assert!(
        root_slots(&media) == planted,
        "the warm restart writes no root slot"
    );
    rewrite(&store, Key::Shard(shard()), |record: ShardRecord| {
        ShardRecord {
            checkpoint: None,
            cut: 0,
            ancestry: Ancestry::default(),
            ..record
        }
    });
    let cold = served_after_restart((store, media.clone()), &[1, 2, 3, 4, 9]);
    let missing: Vec<_> = [1, 2, 3, 4, 9]
        .map(|n| (n, Fetched::Missing, Vec::new()))
        .into();
    assert_eq!(
        cold, missing,
        "the cold restart serves no object of an earlier tenure"
    );
    assert_eq!(
        root_formats(&media, 4096),
        [Some(id); 2],
        "the cold restart reset both slots under the higher root's ID"
    );
}

/// An insert with no portable pair in the tenure's suffix restarts as a miss: the FILL goes out after the
/// tenure's first Publish and no Publish follows it, so only the suffix holds its insert. The INSERT's durable block
/// may stand at or above the certified end, where a load replays it all the same. The restart replays the
/// suffix, omits the entry, reaches `Live` and serves a miss for object 9 and its hits for objects 1 to 4.
#[test]
fn an_insert_with_no_portable_pair_in_the_suffix_restarts_as_a_miss() {
    let filled = staged_over(warm_volume_certified(0), |mut stage| {
        let lands = Lands::Suffix;
        fill_then_publish(
            &mut stage,
            (9, &content(9, 9), true),
            policy_every(20_000_000),
            lands,
        )
    });
    assert_eq!((filled.fill, filled.absent), (Some(Ok(())), 1));
    assert_eq!(filled.published_after, 0, "no cut holds the FILL");
    let served = served_after_restart(filled.volume, &[1, 2, 3, 4, 9]);
    assert_eq!(served, served_after_the_fill(None));
}

/// A suffix that holds an insert with no portable pair and then the removal of its key replays: the restart reaches
/// `Live` and serves a miss for object 9 and its hits for objects 1 to 4.
#[test]
fn an_insert_with_no_portable_pair_and_its_removal_replay_from_the_suffix() {
    let filled = staged_over(warm_volume_certified(0), |mut stage| {
        let lands = Lands::SuffixThenRemoval;
        fill_then_publish(
            &mut stage,
            (9, &content(9, 9), true),
            policy_every(20_000_000),
            lands,
        )
    });
    assert_eq!((filled.fill, filled.absent), (Some(Ok(())), 1));
    assert_eq!(filled.published_after, 0, "no cut holds the FILL");
    let served = served_after_restart(filled.volume, &[1, 2, 3, 4, 9]);
    assert_eq!(served, served_after_the_fill(None));
}

/// Control (planted: the warm load refuses the absent pair as it refuses every other malformed pair): the cut that
/// holds a FILL published under an untrusted reading is one its own restart refuses `Unrestorable`, and the
/// restart holds short of `Live`.
#[test]
fn a_planted_refusal_of_the_absent_pair_holds_the_restart() {
    let filled = staged_over(warm_volume_certified(0), |mut stage| {
        fill_then_publish(&mut stage, (9, &content(9, 9), true), policy(), Lands::Cut)
    });
    assert_eq!((filled.fill, filled.absent), (Some(Ok(())), 1));
    let (store, media) = &filled.volume;
    REFUSE_ABSENT.with(|refuse| refuse.set(true));
    let (exit, outcome) = restart_short_of_live((store, &filled.registry, media), || storage(1));
    REFUSE_ABSENT.with(|refuse| refuse.set(false));
    assert!(matches!(exit, Exit::Held { .. }), "{exit:?}");
    assert_eq!(outcome, Some(UNRESTORABLE));
}

/// Tenure A FILLs object 9 under an untrusted reading and publishes it in its cut; its restart, tenure B, FILLs
/// object 10 where `lands` places it. Returns the units of A's entry and of B's, and what tenure B left.
fn reused_after_a_restart(lands: Lands) -> ((u64, u32), (u64, u32), Filled) {
    let first = staged_over(warm_volume_certified(0), |mut stage| {
        fill_then_publish(&mut stage, (9, &content(9, 9), true), policy(), Lands::Cut)
    });
    assert_eq!((first.fill, first.absent), (Some(Ok(())), 1));
    let second = staged_over_on(
        first.volume,
        first.registry,
        || storage(1),
        |mut stage| {
            fill_then_publish(
                &mut stage,
                (10, &content(10, 10), false),
                policy_every(20_000_000),
                lands,
            )
        },
    );
    assert_eq!((second.fill, second.absent), (Some(Ok(())), 0));
    match lands {
        Lands::Cut => assert!(second.published_after >= 1, "B's cut holds object 10"),
        _ => assert_eq!(second.published, 0, "the record still names A's checkpoint"),
    }
    (first.units.unwrap(), second.units.unwrap(), second)
}

/// What a restart over tenure B's volume serves of objects 1 to 4, 9 and 10 when B's FILL of object 10 took the
/// units of A's omitted entry of object 9: object 10's bytes, a miss for object 9 and the hits for objects 1 to 4.
fn reuse_served() -> Vec<(u8, Fetched, Vec<u8>)> {
    served_after_the_fill(None)
        .into_iter()
        .chain([(10, Fetched::Complete, content(10, 10))])
        .collect()
}

/// The units an omitted live-only entry leaves free carry a later FILL across a second restart. Tenure A FILLs object
/// 9 under an untrusted reading and publishes it in its cut; A's restart omits the entry and frees its units, and
/// tenure B's FILL of object 10 takes them, in another slot. B's restart then serves object 10's bytes, a miss for
/// object 9 and the hits for objects 1 to 4, both when it loads B's newer checkpoint and when it loads A's
/// checkpoint, which still holds object 9's entry, with B's suffix replayed over it. The INSERT's durable block may
/// stand at or above the certified end, where a load replays it all the same.
///
/// Control (planted: every load retains an entry whose pair is absent as a member that never expires): A's restart
/// keeps object 9's entry and its units, so B's FILL takes other units and B's restart serves object 9, and the
/// case fails at each landing.
#[test]
fn units_an_omitted_live_only_entry_freed_carry_a_later_fill_across_a_second_restart() {
    for retain in [false, true] {
        RETAIN_ABSENT.with(|planted| planted.set(retain));
        for lands in [Lands::Cut, Lands::SuffixOverLoaded] {
            let (nine, ten, second) = reused_after_a_restart(lands);
            let keys = [1, 2, 3, 4, 9, 10];
            let served =
                served_after_restart_on(second.volume, second.registry, || storage(1), &keys);
            let reused = ten == nine && served == reuse_served();
            assert_eq!(
                reused, !retain,
                "retained {retain}: object 9 at {nine:?}, 10 at {ten:?}, {served:?}"
            );
        }
    }
    RETAIN_ABSENT.with(|planted| planted.set(false));
}

/// A later level's entry over the same units supersedes a checkpoint entry: with the retention planted only at B's
/// restart, which loads A's checkpoint with object 9's entry and B's suffix whose insert of object 10 holds the same
/// units in another slot, the suffix replay supersedes object 9's entry (ONE-OWNER in
/// `storage::recovery::delta_replay`: an entry sharing a payload unit with an entry of a later level is superseded),
/// and the restart serves what the unplanted load serves.
#[test]
fn a_suffix_insert_over_the_freed_units_supersedes_a_retained_entry_of_the_cut() {
    let (nine, ten, second) = reused_after_a_restart(Lands::SuffixOverLoaded);
    assert_eq!(ten, nine);
    RETAIN_ABSENT.with(|planted| planted.set(true));
    let keys = [1, 2, 3, 4, 9, 10];
    let served = served_after_restart_on(second.volume, second.registry, || storage(1), &keys);
    RETAIN_ABSENT.with(|planted| planted.set(false));
    assert_eq!(served, reuse_served());
}

/// A volume the record names this host's at `E = 4`, with a named checkpoint of objects `1..=4` whose entries hold
/// present pairs, and one certified suffix whose one block holds an INSERT of object 2 bound live-only: a later
/// publication of object 2, in its own slot and units, whose pair is `PortableExpiry::ABSENT`. No record of the
/// suffix removes the checkpoint's entry of object 2, so only the INSERT supersedes it.
fn live_only_over_the_cut() -> (Shared, Media) {
    let capturing = crate::storage::session_at(3, 0);
    let before = capturing.get();
    let replaced = Some((2, content(2, 0xee)));
    let (a, replace) = tenure_replacing(capturing, 4, |n| content(n, n), replaced);
    let insert = live_only_insert(&replace.expect("the replacement's record"));
    let lap = region();
    let recorded = [Suffix {
        session: before,
        start: lap,
        certified: lap + 1,
        end: lap + 1,
    }];
    let records = shard_store_with(a.named, false, 4, (lap, &recorded));
    let at = block_unit(lap) as usize * IO_UNIT;
    let block = suffix_block(before, lap, &[insert]);
    a.media.borrow_mut()[at..at + IO_UNIT].copy_from_slice(&block);
    (records, a.media)
}

/// A live-only later version of a key supersedes the checkpoint's version of it. The checkpoint holds object 2 with a
/// present pair and the certified suffix an INSERT of object 2 whose pair is `PortableExpiry::ABSENT`. The replay
/// supersedes the checkpoint's entry by its key (`delta_replay::keys`, `Patch::fate`), the conversion omits the
/// INSERT's entry as live-only, and the restart serves a miss for object 2, where serving the checkpoint's version
/// would restore an older binding the INSERT replaced, and its hits for objects 1, 3 and 4.
///
/// Control (planted: the replay drops every insert before it applies, `ReplayPlant::DropInserts`): the checkpoint's
/// entry of object 2 stays, the restart serves its bytes, and the case fails.
#[test]
fn a_live_only_insert_in_the_suffix_supersedes_the_cut_s_version_of_its_key() {
    let keys = [1, 2, 3, 4];
    let expected: Vec<_> = keys
        .iter()
        .map(|&n| match n {
            2 => (n, Fetched::Missing, Vec::new()),
            n => (n, Fetched::Complete, content(n, n)),
        })
        .collect();
    for dropped in [false, true] {
        REPLAY_PLANT.with(|plant| plant.set(dropped.then_some(ReplayPlant::DropInserts)));
        let served = served_after_restart(live_only_over_the_cut(), &keys);
        REPLAY_PLANT.with(|plant| plant.set(None));
        assert_eq!(
            served == expected,
            !dropped,
            "dropped {dropped}: {served:?}"
        );
        if dropped {
            assert_eq!(served[1], (2, Fetched::Complete, content(2, 2)));
        }
    }
}

/// What a restart over `volume` on `registry` holds once its session is active, read from the tables before any
/// FILL: whether slot `slot` is resident, whether the allocator holds `units` free, and the resident count.
fn held_after_restart(
    volume: (Shared, Media),
    registry: Control,
    slot: usize,
    units: (u64, u32),
) -> (bool, bool, usize) {
    staged_over_on(
        volume,
        registry,
        || storage(1),
        |mut stage| {
            let storage = stage.storage;
            let mut held = None;
            let served = stage.serve(
                |rounds, _, stop| {
                    if held.is_none() && rounds.client.borrow().state() == SessionState::Active {
                        let resident = slot_resident(storage, slot);
                        held = Some((resident, units_free(storage, units), residents(storage)));
                        stop.store(true, Ordering::Release);
                    }
                },
                |_: &mut TestOwner<'_>, _| {},
            );
            assert_eq!(served.exit, Exit::Stopped);
            held.expect("the session became active")
        },
    )
}

/// Tenure A FILLs object 9 under an untrusted reading and publishes it in its cut; its restart, tenure B, omits the
/// entry, FILLs object 10 into the units it freed, and stops before that FILL publishes. Returns the slot and units
/// of A's entry and what tenure B left.
fn reused_before_a_crash() -> (usize, (u64, u32), Filled) {
    let first = staged_over(warm_volume_certified(0), |mut stage| {
        fill_then_publish(&mut stage, (9, &content(9, 9), true), policy(), Lands::Cut)
    });
    assert_eq!((first.fill, first.absent), (Some(Ok(())), 1));
    let second = staged_over_on(
        first.volume,
        first.registry,
        || storage(1),
        |mut stage| {
            fill_then_publish(
                &mut stage,
                (10, &content(10, 10), false),
                policy_every(20_000_000),
                Lands::Unpublished,
            )
        },
    );
    let (slot, units) = (first.slot.unwrap(), first.units.unwrap());
    assert_eq!(second.fill, None, "object 10's FILL never published");
    assert_eq!(second.published, 0, "the record still names A's checkpoint");
    assert_eq!(
        second.units,
        Some(units),
        "object 10's payload took object 9's units"
    );
    assert_ne!(
        second.slot,
        Some(slot),
        "object 10's FILL holds another slot"
    );
    (slot, units, second)
}

/// The units an omitted live-only entry freed stay free at a load of the older checkpoint after a crash lost the
/// later FILL that took them. Tenure A FILLs object 9 under an untrusted reading and publishes it in its cut; A's
/// restart, tenure B, omits the entry, and B's FILL of object 10 writes its payload over the units it freed; B
/// crashes before that FILL publishes, so no record of it is recoverable and no later entry supersedes object 9's.
/// B's restart loads A's checkpoint, which still holds object 9's entry: the tables show its slot not resident, its
/// units free and the four objects of the predecessor's cut resident. A GET of object 9 would miss either way, since a
/// retained entry over the rewritten units fails identity at residency, so the case reads the tables.
///
/// Control (planted: that load retains an entry whose pair is absent as a member that never expires): object 9's slot
/// is resident and the warm hold holds its units, which now carry object 10's bytes, and the case fails.
#[test]
fn units_an_omitted_live_only_entry_freed_stay_free_when_a_crash_loses_the_later_fill_s_insert() {
    for retain in [false, true] {
        let (slot, units, second) = reused_before_a_crash();
        RETAIN_ABSENT.with(|planted| planted.set(retain));
        let held = held_after_restart(second.volume, second.registry, slot, units);
        RETAIN_ABSENT.with(|planted| planted.set(false));
        assert_eq!(
            held == (false, true, 4),
            !retain,
            "retained {retain}: object 9's slot {slot} and units {units:?} read {held:?}"
        );
        if retain {
            assert_eq!(held, (true, false, 5));
        }
    }
}

const UNTRUSTED: Reading = Reading::untrusted(Untrusted::UnorderedWriter);

type Left = ((Shared, Media), Control);

#[derive(Debug, Clone, Copy)]
enum Step {
    Fill(u8),
    Refill(u8),
    Expiring(u8),
    Wide(u8),
    WideExpiring(u8),
    Invalidate(u8),
    Cut,
    Seal,
    Reads(Reading),
    Sample(u64),
    Get(u8),
    Periodic,
}

type Fill = (u8, (u64, u32), (u64, u32));

#[derive(Debug, Default)]
struct Ran {
    filled: Vec<Fill>,
    served: Vec<(u8, Fetched, Vec<u8>)>,
    durable: u64,
}

fn run_steps(stage: &mut Stage<'_>, steps: &[Step]) -> Ran {
    let mut duties = capture_duties_under(stage, policy_every(20_000_000));
    let storage = stage.storage;
    let store = stage.store.clone();
    let script = stage.clock.clone();
    let at = Cell::new(0);
    let mut filling: Filling<'_> = None;
    let mut id = None;
    let (mut filled, mut served) = (Vec::new(), Vec::new());
    let mut get: Option<GetRun<'_>> = None;
    let ended = Cell::new(false);
    let (ending, _) = stage.serve_until(
        |rounds, _, stop| {
            if ended.get() {
                stop.store(true, Ordering::Release);
            }
            if let Some(Step::Get(n)) = steps.get(at.get()) {
                let run = get.get_or_insert_with(|| GetRun::new(std::slice::from_ref(n)));
                if run.turn(rounds) {
                    served.extend(get.take().into_iter().flat_map(|run| run.done));
                    at.set(at.get() + 1);
                }
            }
        },
        |owner, now| {
            let exit = duties.turn(owner, now);
            let idle = matches!(duties.capture.as_ref().unwrap().pass, Pass::Idle);
            let sealed = || {
                let _ = storage.with_suffix(|log| log.flush_due(u64::MAX));
                storage.with_suffix(|log| log.idle()).unwrap_or(false)
            };
            let step = steps.get(at.get()).filter(|_| duties.open == Open::Opened);
            let done = match step.copied() {
                Some(
                    Step::Fill(n)
                    | Step::Refill(n)
                    | Step::Expiring(n)
                    | Step::Wide(n)
                    | Step::WideExpiring(n),
                ) => {
                    let (body, until) = match step {
                        Some(Step::Refill(_)) => (0x99, u64::MAX),
                        Some(Step::Expiring(_) | Step::WideExpiring(_)) => (n, LIVE_NS),
                        _ => (n, u64::MAX),
                    };
                    id = filling.as_ref().map(|(fill, _)| fill.id()).or(id);
                    let bytes = match step {
                        Some(Step::Wide(_) | Step::WideExpiring(_)) => wide(n),
                        _ => content(n, body),
                    };
                    let payload = (n, &bytes[..]);
                    let outcome = fill_bytes_until(owner, storage, &mut filling, payload, until);
                    if let Some(outcome) = outcome {
                        assert_eq!(outcome, Ok(()), "the FILL of object {n}");
                        let id = id.take().expect("the FILL reserved");
                        let pair = held_pair(storage, id.slot_index());
                        filled.push((n, held_units(storage, id), pair));
                    }
                    outcome.is_some()
                }
                Some(Step::Invalidate(n)) => {
                    let mut budget = WorkBudget::new(1 << 20);
                    let removed = owner.invalidate(&object_key(n), 4, &mut budget);
                    assert!(removed.is_ok(), "the INVALIDATE of object {n}");
                    true
                }
                Some(Step::Cut) => {
                    published(&duties) >= 1 && idle && cut_covers_the_log(&store, storage)
                }
                Some(Step::Seal) => sealed(),
                Some(Step::Reads(reading)) => {
                    script.queue(&[reading]);
                    true
                }
                Some(Step::Sample(ns)) => {
                    set_clock(storage, &[Some(ns)]);
                    true
                }
                Some(Step::Periodic) => {
                    duties.period_only = true;
                    true
                }
                Some(Step::Get(_)) | None => false,
            };
            at.set(at.get() + usize::from(done));
            ended.set(at.get() == steps.len() && sealed());
            exit
        },
    );
    assert_eq!(ending.exit, Exit::Stopped);
    let durable = storage.with_suffix(|log| log.durable()).unwrap_or(0);
    Ran {
        filled,
        served,
        durable,
    }
}

fn left_by(stage: &Stage<'_>) -> Left {
    let volume = (stage.store.clone(), stage.media.clone());
    (volume, stage.registry.clone())
}

fn fresh(reading: Reading, steps: &[Step]) -> (Left, Ran) {
    staged_fresh_reading(fresh_store(), (|| storage(1), reading), |mut stage| {
        let ran = run_steps(&mut stage, steps);
        (left_by(&stage), ran)
    })
}

struct Opened {
    left: Left,
    named: Option<NamedCheckpoint>,
    counts: (u64, u64, u64, u64),
    resident: usize,
    ran: Ran,
}

type Held = (MetadataOutcome, (Option<LoadCause>, Option<ClockReason>));

fn restart(left: &Left, reading: Reading, steps: &[Step]) -> Result<Opened, Held> {
    struct Unobserved;
    impl Drop for Unobserved {
        fn drop(&mut self) {
            REFUSED.with(|observer| observer.replace(None));
        }
    }
    let _unobserved = Unobserved;
    let caused = Rc::new(Cell::new((None, None)));
    let seen = Rc::clone(&caused);
    REFUSED.with(|observer| {
        observer.replace(Some(Box::new(move |unbrought, _| {
            if let Custody::Owner(owner) = &unbrought.custody {
                let warm = owner.recovery_report().warm;
                seen.set((warm.cause, warm.reason));
            }
        })));
    });
    let ((store, media), registry) = left;
    let volume = (store.clone(), media.clone());
    staged_reading_on(volume, registry.clone(), reading, |staged| match staged {
        Ok(mut stage) => {
            let named = shard_record(&stage.store).checkpoint;
            let (counts, resident) = (load_counts(&stage), residents(stage.storage));
            let ran = run_steps(&mut stage, steps);
            Ok(Opened {
                left: left_by(&stage),
                named,
                counts,
                resident,
                ran,
            })
        }
        Err((exit, outcome)) => {
            assert!(matches!(exit, Exit::Held { .. }), "{exit:?}");
            Err((outcome.expect("the volume's outcome"), caused.get()))
        }
    })
}

fn opened(left: &Left, reading: Reading, steps: &[Step]) -> Opened {
    restart(left, reading, steps).unwrap_or_else(|held| panic!("the restart held: {held:?}"))
}

fn clocked() -> Held {
    let cause = (Some(LoadCause::Clock), Some(ClockReason::WriterOrder));
    (UNRESTORABLE, cause)
}

fn saved(((store, media), _): &Left, durable: u64) -> [Vec<(u8, bool)>; 2] {
    let record = shard_record(store);
    let named = record.checkpoint.expect("the record names a checkpoint");
    let pair = |entry: &crate::storage::CaptureEntry| {
        let n = (1..=32).find(|&n| object_key(n) == entry.key);
        let present = (entry.deadline_ns, entry.lifetime_ms) != (0, 0);
        (n.expect("an object of these cases"), present)
    };
    let rows = checkpoint_entries(&storage(1), media, (shard(), named));
    let last = *record.ancestry.as_slice().last().expect("a suffix");
    let from = last.start.max(record.cut).min(durable);
    let records = range_records(&media.borrow(), last.session, from..durable);
    let inserts = records.iter().filter_map(|record| match record {
        SuffixRecord::Insert(entry) => Some(pair(entry)),
        SuffixRecord::Replace { new, .. } => Some(pair(new)),
        SuffixRecord::Remove { .. } => None,
    });
    [rows.iter().map(pair).collect(), inserts.collect()]
}

fn absent_volume() -> (Left, Ran) {
    let (left, ran) = fresh(UNTRUSTED, &[Step::Fill(9), Step::Cut, Step::Fill(10)]);
    assert_eq!(
        saved(&left, ran.durable),
        [vec![(9, false)], vec![(10, false)]]
    );
    (left, ran)
}

fn missing(n: u8) -> (u8, Fetched, Vec<u8>) {
    (n, Fetched::Missing, Vec::new())
}

/// When every saved pair is `(0, 0)`, a restart under a refused clock reaches `Live`, answers misses for objects 9
/// and 10, and serves a new FILL.
#[test]
fn a_restart_under_a_refused_clock_opens_a_volume_whose_saved_pairs_are_all_absent() {
    let width = clock_width(&storage(1));
    let reads = |width: u64| Reading {
        earliest: T,
        latest: T + width,
        trust: Trust::Trusted,
    };
    let kept = opened(&kept_in_the_cut(), reads(width), &[]);
    assert_eq!(
        kept.counts.0, 1,
        "a reading of the contract's width installs the present pair"
    );
    let held = restart(&kept_in_the_cut(), reads(width + 1), &[]).map(|opened| opened.counts);
    let too_wide = ClockReason::Contract(ClockContractFailure::WidthExceeded);
    assert_eq!(
        held,
        Err((UNRESTORABLE, (Some(LoadCause::Clock), Some(too_wide)))),
        "the verdict refuses a reading marked trusted that is one nanosecond wider"
    );
    for (name, reading) in [
        ("untrusted", UNTRUSTED),
        ("trusted and too wide", reads(width + 1)),
    ] {
        let (left, _) = absent_volume();
        let named = shard_record(&left.0.0).checkpoint;
        let steps = [Step::Get(9), Step::Get(10), Step::Fill(11), Step::Get(11)];
        let opened = opened(&left, reading, &steps);
        assert_eq!(
            (opened.counts, opened.resident),
            ((0, 2, 0, 0), 0),
            "{name}"
        );
        assert_eq!(
            opened.named, named,
            "{name}: the record keeps its checkpoint"
        );
        let hit = (11, Fetched::Complete, content(11, 11));
        assert_eq!(opened.ran.served, [missing(9), missing(10), hit], "{name}");
    }
}

#[test]
fn a_restart_under_a_refused_clock_opens_a_checkpoint_of_no_entry() {
    let steps = [Step::Fill(9), Step::Invalidate(9), Step::Cut];
    let (left, ran) = fresh(UNTRUSTED, &steps);
    assert_eq!(saved(&left, ran.durable), [vec![], vec![]]);
    let steps = [Step::Get(9), Step::Fill(11), Step::Get(11)];
    let opened = opened(&left, UNTRUSTED, &steps);
    assert_eq!((opened.counts, opened.resident), ((0, 0, 0, 0), 0));
    let hit = (11, Fetched::Complete, content(11, 11));
    assert_eq!(opened.ran.served, [missing(9), hit]);
}

fn kept_in_the_cut() -> Left {
    let (left, ran) = fresh(TRUSTED, &[Step::Fill(9), Step::Cut]);
    assert_eq!(saved(&left, ran.durable), [vec![(9, true)], vec![]]);
    left
}

fn absent_cut() -> Left {
    let (left, ran) = fresh(UNTRUSTED, &[Step::Fill(9), Step::Cut]);
    assert_eq!(saved(&left, ran.durable), [vec![(9, false)], vec![]]);
    left
}

fn kept_in_the_suffix() -> Left {
    let second = opened(&absent_cut(), TRUSTED, &[Step::Fill(10)]);
    let pairs = saved(&second.left, second.ran.durable);
    assert_eq!(pairs, [vec![(9, false)], vec![(10, true)]]);
    second.left
}

fn removed_from_the_cut() -> Left {
    let second = opened(&kept_in_the_cut(), TRUSTED, &[Step::Invalidate(9)]);
    let pairs = saved(&second.left, second.ran.durable);
    assert_eq!(pairs, [vec![(9, true)], vec![]]);
    second.left
}

fn superseded_in_the_cut() -> Left {
    let (left, first) = fresh(TRUSTED, &[Step::Expiring(9), Step::Cut]);
    assert_eq!(saved(&left, first.durable), [vec![(9, true)], vec![]]);
    let second = opened(&left, LATER, &[Step::Reads(UNTRUSTED), Step::Fill(10)]);
    assert_eq!(
        second.counts,
        (0, 0, 1, 0),
        "the load omits object 9 as expired"
    );
    assert_eq!(
        second.ran.filled[0].1, first.filled[0].1,
        "the run of object 9"
    );
    let pairs = saved(&second.left, second.ran.durable);
    assert_eq!(pairs, [vec![(9, true)], vec![(10, false)]]);
    second.left
}

fn removed_from_the_suffix() -> Left {
    let steps = [Step::Fill(10), Step::Invalidate(10)];
    let second = opened(&absent_cut(), TRUSTED, &steps);
    let pairs = saved(&second.left, second.ran.durable);
    assert_eq!(pairs, [vec![(9, false)], vec![(10, true)]]);
    second.left
}

/// One present saved pair holds the restart `Unrestorable` with cause `Clock` and reason `WriterOrder`, whether the
/// replay kept its entry, a record removed it, or an insert superseded it.
#[test]
fn one_present_pair_keeps_the_clock_s_refusal_wherever_the_replay_leaves_it() {
    type Build = fn() -> Left;
    let places: [(&str, Build, bool); 5] = [
        ("a checkpoint entry that stays", kept_in_the_cut, false),
        ("a suffix insert that stays", kept_in_the_suffix, false),
        (
            "a checkpoint entry a record removed",
            removed_from_the_cut,
            true,
        ),
        (
            "a checkpoint entry an absent insert superseded",
            superseded_in_the_cut,
            true,
        ),
        (
            "a suffix insert a later record removed",
            removed_from_the_suffix,
            true,
        ),
    ];
    for (place, build, hidden) in places {
        for plant in [false, true] {
            let left = build();
            KEPT_PAIRS_ALONE.with(|armed| armed.set(plant));
            let risen = restart(&left, UNTRUSTED, &[]);
            KEPT_PAIRS_ALONE.with(|armed| armed.set(false));
            let held = risen.map(|opened| opened.counts).err();
            let opened = "a load under a refused clock opened over a saved pair that is present";
            let expected = (!(plant && hidden)).then(clocked);
            assert_eq!(held, expected, "{place}, planted {plant}: {opened}");
        }
    }
}

#[test]
fn a_present_insert_behind_a_hole_refuses_the_load_as_damage_ahead_of_the_clock() {
    for (cut, nine) in [(absent_cut as fn() -> Left, false), (kept_in_the_cut, true)] {
        let steps = [Step::Fill(10), Step::Seal, Step::Fill(11)];
        let second = opened(&cut(), TRUSTED, &steps);
        let pairs = saved(&second.left, second.ran.durable);
        assert_eq!(pairs, [vec![(9, nine)], vec![(10, true), (11, true)]]);
        let ((store, media), _) = &second.left;
        let last = *shard_record(store).ancestry.as_slice().last().unwrap();
        let block_of = |n: u8| {
            let holds = |lsn: &u64| {
                let unit = block_unit(*lsn) as usize;
                let records = block_records_at(&media.borrow(), unit, last.session, *lsn);
                let inserts = |record: &SuffixRecord| matches!(record, SuffixRecord::Insert(entry) if entry.key == object_key(n));
                records.iter().any(inserts)
            };
            (last.start..second.ran.durable).find(holds)
        };
        assert_eq!(
            shard_record(store).cut,
            0,
            "the second tenure published no cut"
        );
        let (ten, eleven) = (block_of(10).unwrap(), block_of(11).unwrap());
        assert!(
            ten < eleven,
            "object 11's INSERT lies behind object 10's block"
        );
        media.borrow_mut()[block_unit(ten) as usize * IO_UNIT + IO_UNIT / 2] ^= 0xff;
        let stale = MetadataOutcome::Unloadable(LoadRefusal::StaleWrite);
        for reading in [UNTRUSTED, TRUSTED] {
            let held = restart(&second.left, reading, &[]).map(|opened| opened.counts);
            assert_eq!(held, Err((stale, (Some(LoadCause::Saved), None))));
        }
    }
}

const LATER_SAMPLE: u64 = 2_000_001;

fn present_tail() -> (Opened, Suffix, u64) {
    present_tail_of(Step::Fill(10))
}

fn present_tail_of(tenth: Step) -> (Opened, Suffix, u64) {
    let steps = [
        Step::Periodic,
        Step::Reads(UNTRUSTED),
        Step::Fill(12),
        Step::Invalidate(12),
        Step::Seal,
        Step::Sample(LATER_SAMPLE),
        Step::Reads(TRUSTED),
        tenth,
    ];
    let second = opened(&absent_cut(), TRUSTED, &steps);
    let pairs = saved(&second.left, second.ran.durable);
    assert_eq!(pairs, [vec![(9, false)], vec![(12, false), (10, true)]]);
    let last = *shard_record(&second.left.0.0)
        .ancestry
        .as_slice()
        .last()
        .unwrap();
    let tail = second.ran.durable - 1;
    assert!(
        last.start <= last.certified && last.certified < tail,
        "object 10's block is the suffix's last and lies above its certified end: {last:?}"
    );
    (second, last, tail)
}

#[test]
fn a_present_pair_in_an_unflushed_tail_opens_under_a_refused_clock_and_stays_lost() {
    let _never = caller_never_maintains(
        "the third tenure's second FILL reuses object 10's units before any retired run returns",
    );
    for (present, whole) in [(true, false), (false, false), (false, true)] {
        let name =
            format!("the refill's pair present {present}, the fourth load under OpenTail {whole}");
        let (second, last, tail) = present_tail();
        let media = &second.left.0.1;
        let at = block_unit(tail) as usize * IO_UNIT + IO_UNIT / 2;
        media.borrow_mut()[at] ^= 0xff;
        let later = if present { TRUSTED } else { UNTRUSTED };
        let steps = [Step::Reads(later), Step::Fill(13), Step::Fill(11)];
        let third = opened(&second.left, UNTRUSTED, &steps);
        assert_eq!(
            third.counts,
            (0, 1, 0, 0),
            "{name}: the load reads object 9's entry alone"
        );
        let (_, units, pair) = third.ran.filled[1];
        assert_eq!(units, second.ran.filled[1].1, "{name}: object 10's units");
        assert_eq!(pair != (0, 0), present, "{name}: object 11's pair");
        let record = shard_record(&third.left.0.0);
        let closed = record.ancestry.as_slice().iter();
        let closed = closed.filter(|suffix| suffix.session == last.session);
        let ends: Vec<u64> = closed.map(|suffix| suffix.certified).collect();
        assert_eq!(
            ends,
            [tail],
            "{name}: the open raised that suffix's certified end from {} to the hole",
            last.certified
        );
        media.borrow_mut()[at] ^= 0xff;
        REPLAY_PLANT.with(|plant| plant.set(whole.then_some(ReplayPlant::OpenTail)));
        let fourth = restart(&third.left, later, &[Step::Get(10), Step::Get(11)]);
        REPLAY_PLANT.with(|plant| plant.set(None));
        let seen = fourth.map(|opened| (opened.counts.0, opened.ran.served));
        let expected = match (present, whole) {
            (true, _) => {
                let hit = (11, Fetched::Complete, content(11, 11));
                Ok((2, vec![missing(10), hit]))
            }
            (false, false) => Ok((0, vec![missing(10), missing(11)])),
            (false, true) => Err(clocked()),
        };
        assert_eq!(seen, expected, "{name}");
    }
}

type Unpublished = ((u64, u32), Result<(), FillPublishError>);

fn stopped_ahead_of_its_reservation(
    left: &Left,
    reading: Reading,
    fill: bool,
) -> (Left, Option<Unpublished>) {
    let ((store, media), registry) = left;
    let volume = (store.clone(), media.clone());
    staged_reading_on(volume, registry.clone(), reading, |staged| {
        let mut stage = staged.unwrap_or_else(|short| panic!("the restart held: {short:?}"));
        let mut duties = capture_duties_under(&stage, policy_every(20_000_000));
        duties.lane.inline_mut().hold();
        let storage = stage.storage;
        let mut filling: Filling<'_> = None;
        let (mut units, mut published) = (None, None);
        let mut holding = None;
        let done = Cell::new(false);
        let (ending, _) = stage.serve_until(
            |_, _, stop| {
                if done.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                if duties.open != Open::Confirming {
                    duties.lane.inline_mut().release();
                    return exit;
                }
                assert!(
                    !log_open(storage),
                    "the log is closed while the open confirms"
                );
                assert!(
                    !owner.lends_ahead(),
                    "a tenure that published nothing sends no command ahead of its body's check"
                );
                if fill && published.is_none() {
                    if holding.is_none() {
                        let body = content(13, 13).len() - 4;
                        let held = reserve_at(storage, &object_key(13), CacheVersion(0), 4, body);
                        holding = Some(held.expect("a FILL reserves while the log is closed"));
                    }
                    if let Some((fill, _)) = filling.as_ref() {
                        units = Some(held_units(storage, fill.id()));
                    }
                    published = fill_step(owner, storage, &mut filling, 11);
                }
                done.set(!fill || published.is_some());
                exit
            },
        );
        assert_eq!(ending.exit, Exit::Stopped);
        assert_eq!(duties.open, Open::Confirming, "the open ended confirming");
        (left_by(&stage), units.zip(published))
    })
}

#[test]
fn a_tail_entry_a_later_load_installs_over_units_a_payload_write_took_answers_a_miss() {
    let _never = caller_never_maintains(
        "the third start's FILL reuses object 10's units before any retired run returns",
    );
    let arms = [
        (UNTRUSTED, false),
        (UNTRUSTED, true),
        (TRUSTED, false),
        (TRUSTED, true),
    ];
    for (reading, fill) in arms {
        let name = format!(
            "the third start reads {:?}, its FILL writes {fill}",
            reading.trust
        );
        let (second, last, tail) = present_tail();
        let ((store, media), _) = &second.left;
        let before = shard_record(store);
        let at = block_unit(tail) as usize * IO_UNIT + IO_UNIT / 2;
        media.borrow_mut()[at] ^= 0xff;
        let (left, filled) = stopped_ahead_of_its_reservation(&second.left, reading, fill);
        let history = Err(FillPublishError::History);
        let expected = fill.then_some((second.ran.filled[1].1, history));
        assert_eq!(
            filled, expected,
            "{name}: the FILL took object 10's units and its publication ended on the closed log"
        );
        let after = shard_record(&left.0.0);
        assert_eq!(
            (after.checkpoint, after.cut, after.ancestry.as_slice()),
            (before.checkpoint, before.cut, before.ancestry.as_slice()),
            "{name}: the third tenure recorded no certified end above {} and no suffix",
            last.certified
        );
        media.borrow_mut()[at] ^= 0xff;
        let steps = [Step::Get(9), Step::Get(10), Step::Get(11)];
        let trusted = opened(&left, TRUSTED, &steps);
        assert_eq!(
            (trusted.counts.0, trusted.resident),
            (1, 1),
            "{name}: the fourth load read the tail block whole and installed object 10"
        );
        let ten = match fill {
            true => missing(10),
            false => (10, Fetched::Complete, content(10, 10)),
        };
        assert_eq!(trusted.ran.served, [missing(9), ten, missing(11)], "{name}");
        let refused = restart(&left, UNTRUSTED, &steps).map(|opened| opened.counts);
        assert_eq!(refused, Err(clocked()), "{name}: object 10's present pair");
    }
}

const WIDE: usize = 2 * crate::storage::volume_fixture::BUFFER as usize + 6000;

const NEW: u8 = 60;

struct WideCaps;

impl WideCaps {
    fn hold() -> Self {
        CAPS.with(|caps| caps.set(Some((16, WIDE))));
        Self
    }
}

impl Drop for WideCaps {
    fn drop(&mut self) {
        CAPS.with(|caps| caps.set(None));
    }
}

fn wide(n: u8) -> Vec<u8> {
    let body = (0..WIDE as u32 - 4).map(|at| n ^ (at.wrapping_mul(0x9E37_79B1) >> 24) as u8);
    object_key(n)[..4].iter().copied().chain(body).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lends {
    Confirming,
    Opened,
    Published,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ends {
    Refuted,
    HeaderHeld,
    Landed,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Lent {
    installed: u64,
    reserved: Option<FillReserveError>,
    units: (u64, u32),
    ahead: bool,
    log_open: bool,
    published: u64,
    answers: Vec<Option<ReceiveError>>,
    sent: Vec<usize>,
    offers: Vec<Result<usize, ReceiveError>>,
    owed: (usize, bool),
    refused: Option<ReceiveError>,
    ended: Option<Result<(), FillPublishError>>,
    last: (usize, bool),
}

struct LentOver {
    left: Left,
    seen: Lent,
    payload: Vec<u8>,
    cut: Vec<std::ops::Range<usize>>,
}

fn extent_bytes(units: (u64, u32)) -> std::ops::Range<usize> {
    let start = (layout().units + units.0) as usize * IO_UNIT;
    start..start + units.1 as usize * IO_UNIT
}

fn extent_writes(control: &SimControl, units: (u64, u32)) -> usize {
    let bytes = extent_bytes(units);
    let inside = |attempt: &&crate::storage::device::sim::Attempt| {
        let start = attempt.start as usize;
        start < bytes.end && bytes.start < start + attempt.bytes.len()
    };
    control.attempts().iter().filter(inside).count()
}

fn served_as(
    served: &(u8, Fetched, Vec<u8>),
    cut: &[std::ops::Range<usize>],
    (old, lent): (&[u8], &[u8]),
) -> (Fetched, usize, Vec<&'static str>) {
    let (_, outcome, bytes) = served;
    let chunk = |range: &std::ops::Range<usize>| match bytes.get(range.clone()) {
        None => "short",
        Some(chunk) if chunk == &old[range.clone()] => "old",
        Some(chunk) if chunk == &lent[range.clone()] => "lent",
        Some(_) => "other",
    };
    (*outcome, bytes.len(), cut.iter().map(chunk).collect())
}

fn lend_piece<'w>(
    owner: &mut TestOwner<'w>,
    fill: &mut WritableFill<'w, 'w, TestPlatform>,
    arena: &'w crate::storage::BufferArena<TestPlatform>,
    body: &[u8],
) -> (crate::storage::device::Buffer<'w>, Option<ReceiveError>) {
    let mut packet = arena
        .acquire(PoolKind::ReadResponse)
        .expect("a read buffer for the piece");
    packet.bytes_mut()[IO_UNIT..IO_UNIT + body.len()].copy_from_slice(body);
    let range = packet.source(IO_UNIT..IO_UNIT + body.len());
    let piece = range.expect("the piece lies in its buffer").hold();
    let piece = piece.expect("a device reference to the piece");
    let checksum = Crc32c::detect().checksum(body);
    let refusal = owner.lend_fill(fill, piece, checksum, &mut ample_io());
    (packet, refusal.err().map(|(_, refusal)| refusal))
}

fn lent_over(
    left: &Left,
    (units, old): ((u64, u32), &[u8]),
    (lends, ends, forged): (Lends, Ends, bool),
    reading: Reading,
) -> LentOver {
    let ((store, media), registry) = left;
    let volume = (store.clone(), media.clone());
    let _captures = (ends == Ends::HeaderHeld).then(|| {
        crate::host::serve::loop_tests::CAPTURES.set(true);
        Planted
    });
    staged_reading_on(volume, registry.clone(), reading, |staged| {
        let mut stage = staged.unwrap_or_else(|short| panic!("the restart held: {short:?}"));
        let mut duties = capture_duties_under(&stage, policy_every(20_000_000));
        if lends == Lends::Confirming {
            duties.lane.inline_mut().hold();
        }
        let (storage, arena) = (stage.storage, stage.arena);
        let control = stage.rounds.control.clone();
        let (store, media) = (stage.store.clone(), stage.media.clone());
        control.record_attempts();
        let crc = Crc32c::detect();
        let segment = crate::storage::volume_fixture::BUFFER as usize;
        let bytes = extent_bytes(units);
        let stored = || media.borrow()[bytes.clone()].to_vec();
        let sealed = || {
            let _ = storage.with_suffix(|log| log.flush_due(u64::MAX));
            storage.with_suffix(|log| log.idle()).unwrap_or(false)
        };
        let mut seen = Lent {
            installed: load_counts(&stage).0,
            ..Lent::default()
        };
        let (mut holders, mut packets) = (Vec::new(), Vec::new());
        let mut filling: Option<WritableFill<'_, '_, TestPlatform>> = None;
        let mut owes_publish = lends == Lends::Published;
        let (mut payload, mut cut, mut image) = (Vec::new(), Vec::new(), Vec::new());
        let (mut lent, mut counted, mut turns, mut header) = (0, 0, 0u32, 0);
        let (mut held, mut crash, mut ended) = (None, None, None::<u32>);
        let done = Cell::new(false);
        let (ending, _) = stage.serve_until(
            |_, _, stop| {
                if done.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                let idle = matches!(duties.capture.as_ref().unwrap().pass, Pass::Idle);
                if owes_publish && duties.open == Open::Opened {
                    duties.capture.as_mut().unwrap().publish_due = true;
                    owes_publish = false;
                }
                let reached = match lends {
                    Lends::Confirming => duties.open == Open::Confirming,
                    Lends::Opened => duties.open == Open::Opened,
                    Lends::Published => {
                        duties.open == Open::Opened && idle && published(&duties) >= 1
                    }
                };
                if lends == Lends::Confirming && !reached {
                    duties.lane.inline_mut().release();
                }
                if !(reached || turns > 0) || done.get() {
                    return exit;
                }
                turns += 1;
                assert!(turns < 4_000, "the lent fill ends within its turns");
                if turns == 1 {
                    if lends == Lends::Opened {
                        duties.lane.inline_mut().hold();
                    }
                    image = stored();
                    seen.ahead = owner.lends_ahead();
                    (seen.log_open, seen.published) = (log_open(storage), published(&duties));
                    let mut key = NEW + 1;
                    let below = || (0..units.0).any(|unit| units_free(storage, (unit, 1)));
                    while seen.reserved.is_none() && below() {
                        assert!(
                            key < NEW + 4,
                            "three holds take the free units below the old object's"
                        );
                        match reserve_at(storage, &object_key(key), CacheVersion(0), 4, 40) {
                            Ok(hold) => holders.push(hold),
                            Err(refusal) => seen.reserved = Some(refusal),
                        }
                        key += 1;
                    }
                    let body = WIDE - 4;
                    let fill = match seen.reserved {
                        None => reserve_at(storage, &object_key(NEW), CacheVersion(0), 4, body),
                        Some(refusal) => Err(refusal),
                    };
                    let mut fill = match fill {
                        Ok(fill) => fill,
                        Err(refusal) => {
                            seen.reserved = Some(refusal);
                            ended = Some(turns);
                            return exit;
                        }
                    };
                    seen.units = held_units(storage, fill.id());
                    assert_eq!(
                        seen.units, units,
                        "the lent FILL took the old object's units"
                    );
                    let layout = fill.layout();
                    let record = layout.record();
                    header = record.header_bytes();
                    cut = (0..record.chunk_count())
                        .map(|index| record.chunk(index).expect("a chunk of the record"))
                        .map(|chunk| chunk.start as usize..chunk.end as usize)
                        .collect();
                    let forge = |range: &std::ops::Range<usize>| matching(&old[range.clone()], 8);
                    payload = match forged {
                        true => cut.iter().flat_map(forge).collect(),
                        false => wide(NEW),
                    };
                    assert!(
                        image[header..header + WIDE] == *old,
                        "premise: the units hold the old object's record"
                    );
                    let before = writes(&control);
                    for range in &cut {
                        let body = &payload[range.clone()];
                        let (packet, refusal) = lend_piece(owner, &mut fill, arena, body);
                        seen.answers.push(refusal);
                        seen.sent.push(writes(&control) - before);
                        if refusal.is_some() {
                            break;
                        }
                        packets.push(packet);
                        lent += 1;
                    }
                    filling = Some(fill);
                    return exit;
                }
                let Some(fill) = filling.as_mut() else {
                    let rested = ended.is_some_and(|at| turns >= at + 3);
                    if rested && (lends == Lends::Confirming || sealed()) {
                        seen.last = (extent_writes(&control, units), stored() == image);
                        packets.clear();
                        done.set(true);
                    }
                    return exit;
                };
                let retried = |answer: Result<usize, ReceiveError>| {
                    let waits = matches!(
                        answer,
                        Err(ReceiveError::Owed
                            | ReceiveError::TableFull
                            | ReceiveError::PoolExhausted)
                    );
                    assert!(
                        answer == Ok(0) || waits,
                        "an offer with no byte sends a staged command or waits: {answer:?}"
                    );
                };
                if turns <= 4 {
                    seen.offers
                        .push(owner.receive_fill(fill, &[], &mut ample_io()));
                    if turns == 4 {
                        seen.owed = (extent_writes(&control, units), stored() == image);
                    }
                    if turns == 4 && ends == Ends::Refuted {
                        fill.refuted();
                        seen.refused = owner.receive_fill(fill, &[], &mut ample_io()).err();
                        filling.take().expect("the refuted fill").abort();
                        ended = Some(turns);
                    }
                    return exit;
                }
                while counted < lent {
                    let range = &cut[counted];
                    let checksum = crc.checksum(&payload[range.clone()]);
                    assert!(
                        fill.verified(range.start as u64, checksum),
                        "the fill counts the piece it took"
                    );
                    counted += 1;
                }
                while lent < cut.len() {
                    let body = &payload[cut[lent].clone()];
                    let (packet, refusal) = lend_piece(owner, fill, arena, body);
                    if let Some(refusal) = refusal {
                        retried(Err(refusal));
                        break;
                    }
                    packets.push(packet);
                    lent += 1;
                }
                retried(owner.receive_fill(fill, &[], &mut ample_io()));
                if ends == Ends::HeaderHeld && held.is_none() {
                    use crate::storage::Operation;
                    use crate::storage::device::sim::Captured;
                    let start = bytes.start as u64;
                    let events = control.capture().events;
                    let token = events.iter().find_map(|event| match *event {
                        Captured::Submitted {
                            token,
                            operation: Operation::Write,
                            device,
                            ..
                        } if device.start() == start => Some(token),
                        _ => None,
                    });
                    if let Some(token) = token {
                        control.hold(token);
                        held = Some(token);
                    }
                }
                if let (Some(token), None) = (held, crash.as_ref()) {
                    let landed = stored();
                    if landed[segment..header + WIDE] == payload[segment - header..] {
                        assert!(
                            landed[..segment] == image[..segment],
                            "the held command's units keep the old object's bytes"
                        );
                        let kept = Shared(Rc::new(RefCell::new(store.0.borrow().clone())));
                        crash = Some((kept, Rc::new(RefCell::new(media.borrow().clone()))));
                        control.release(token);
                    }
                    return exit;
                }
                if owner.fill_progress(fill).is_ready() {
                    let fill = filling.take().expect("the ready fill");
                    let mut budget = WorkBudget::new(1024);
                    let published = owner.publish_fill(fill, u64::MAX, 2, &mut budget);
                    seen.ended = Some(published.map(drop));
                    ended = Some(turns);
                }
                exit
            },
        );
        assert_eq!(ending.exit, Exit::Stopped);
        if lends == Lends::Confirming {
            assert_eq!(duties.open, Open::Confirming, "the open ended confirming");
        }
        let left = match crash {
            Some(volume) => (volume, stage.registry.clone()),
            None => left_by(&stage),
        };
        drop(holders);
        LentOver {
            left,
            seen,
            payload,
            cut,
        }
    })
}

fn held_back(installed: u64, units: (u64, u32), log_open: bool) -> Lent {
    Lent {
        installed,
        reserved: None,
        units,
        ahead: false,
        log_open,
        published: 0,
        answers: vec![None, None, None, None, Some(ReceiveError::Owed)],
        sent: vec![0; 5],
        offers: vec![Err(ReceiveError::Owed); 3],
        owed: (0, true),
        refused: Some(ReceiveError::Refuted),
        ended: None,
        last: (0, true),
    }
}

fn matches_the_old_chunks(lent: &LentOver, old: &[u8]) -> bool {
    let crc = Crc32c::detect();
    lent.cut.iter().all(|range| {
        let (new, old) = (&lent.payload[range.clone()], &old[range.clone()]);
        new != old && crc.checksum(new) == crc.checksum(old)
    })
}

#[test]
fn a_lent_fill_over_a_lost_tail_entry_s_units_sends_no_command_ahead_of_its_count_and_the_old_object_reads_whole()
 {
    let _never = caller_never_maintains(
        "the third start's FILL reuses object 10's units before any retired run returns",
    );
    let _wide = WideCaps::hold();
    let old = wide(10);
    for lends in [Lends::Confirming, Lends::Opened] {
        let name = format!("the third start lends while {lends:?}");
        let (second, _, tail) = present_tail_of(Step::Wide(10));
        let units = second.ran.filled[1].1;
        let at = block_unit(tail) as usize * IO_UNIT + IO_UNIT / 2;
        second.left.0.1.borrow_mut()[at] ^= 0xff;
        let plan = (lends, Ends::Refuted, true);
        let third = lent_over(&second.left, (units, &old), plan, TRUSTED);
        assert!(
            matches_the_old_chunks(&third, &old),
            "{name}: premise: each lent chunk has other bytes than the old chunk and its crc32c"
        );
        third.left.0.1.borrow_mut()[at] ^= 0xff;
        let steps = [Step::Get(9), Step::Get(10), Step::Get(NEW)];
        let fourth = opened(&third.left, TRUSTED, &steps);
        let ten = served_as(&fourth.ran.served[1], &third.cut, (&old, &third.payload));
        let later = match lends {
            Lends::Confirming => (1, (Fetched::Complete, WIDE, vec!["old"; 5])),
            _ => (0, (Fetched::Missing, 0, vec!["short"; 5])),
        };
        assert_eq!(
            (third.seen, (fourth.counts.0, ten)),
            (held_back(0, units, lends == Lends::Opened), later),
            "{name}: no write command left ahead of a counted piece and the old extent kept its \
             bytes; then the entries the fourth load installed and what object 10's key answers"
        );
        let others = [&fourth.ran.served[0], &fourth.ran.served[2]];
        assert_eq!(others, [&missing(9), &missing(NEW)], "{name}");
    }
}

#[test]
fn a_lent_fill_on_a_tenure_whose_first_publish_is_acknowledged_sends_payload_commands_while_its_pieces_are_owed()
 {
    let _never = caller_never_maintains(
        "the third start's FILL reuses object 10's units before any retired run returns",
    );
    let _wide = WideCaps::hold();
    let old = wide(10);
    let (second, _, tail) = present_tail_of(Step::Wide(10));
    let units = second.ran.filled[1].1;
    let at = block_unit(tail) as usize * IO_UNIT + IO_UNIT / 2;
    second.left.0.1.borrow_mut()[at] ^= 0xff;
    let plan = (Lends::Published, Ends::Refuted, true);
    let third = lent_over(&second.left, (units, &old), plan, TRUSTED);
    let expected = Lent {
        installed: 0,
        reserved: None,
        units,
        ahead: true,
        log_open: true,
        published: 1,
        answers: vec![None; 5],
        sent: vec![0, 0, 0, 1, 2],
        offers: vec![Ok(0); 3],
        owed: (2, false),
        refused: Some(ReceiveError::Refuted),
        ended: None,
        last: (2, false),
    };
    assert_eq!(
        third.seen, expected,
        "the two commands with no header are out behind the fourth and fifth pieces, none counted"
    );
}

#[test]
fn a_counted_lent_fill_stopped_with_its_header_held_or_landed_leaves_the_old_key_no_byte_of_the_new_object()
 {
    use crate::net::Status;
    let _never = caller_never_maintains(
        "the third start's FILL reuses object 10's units before any retired run returns",
    );
    let _wide = WideCaps::hold();
    let old = wide(10);
    for ends in [Ends::HeaderHeld, Ends::Landed] {
        let name = format!("the third start stops with its fill's commands {ends:?}");
        let (second, _, tail) = present_tail_of(Step::Wide(10));
        let units = second.ran.filled[1].1;
        let at = block_unit(tail) as usize * IO_UNIT + IO_UNIT / 2;
        second.left.0.1.borrow_mut()[at] ^= 0xff;
        let plan = (Lends::Confirming, ends, false);
        let third = lent_over(&second.left, (units, &old), plan, TRUSTED);
        let sent = Lent {
            ended: Some(Err(FillPublishError::History)),
            refused: None,
            last: (3, false),
            ..held_back(0, units, false)
        };
        assert_eq!(
            third.seen, sent,
            "{name}: no command left ahead of a counted piece, three left behind the count and the \
             publication ended on the closed log"
        );
        third.left.0.1.borrow_mut()[at] ^= 0xff;
        let steps = [Step::Get(9), Step::Get(10), Step::Get(NEW)];
        let fourth = opened(&third.left, TRUSTED, &steps);
        let (_, outcome, bytes) = &fourth.ran.served[1];
        let first_command = bytes.len() <= third.cut[2].start;
        assert!(
            first_command && bytes[..] == old[..bytes.len()],
            "{name}: object 10's key hands out bytes of the old object's first command alone"
        );
        let expected = match ends {
            Ends::HeaderHeld => (Fetched::Incomplete(Status::IntegrityError), false),
            _ => (Fetched::Missing, true),
        };
        assert_eq!(
            (fourth.counts.0, (*outcome, bytes.is_empty())),
            (1, expected),
            "{name}: the fourth load installed object 10's entry, and its key answers a read \
             that ends on a chunk check behind old bytes, or a miss with no byte"
        );
        let others = [&fourth.ran.served[0], &fourth.ran.served[2]];
        assert_eq!(others, [&missing(9), &missing(NEW)], "{name}");
    }
}

#[test]
fn a_lent_fill_over_an_expired_omitted_entry_s_units_sends_no_command_ahead_of_its_count_and_the_old_object_reads_whole()
 {
    let _wide = WideCaps::hold();
    let old = wide(9);
    for lends in [Lends::Confirming, Lends::Opened] {
        let name = format!("the second start lends while {lends:?}");
        let (left, first) = fresh(TRUSTED, &[Step::WideExpiring(9), Step::Cut]);
        assert_eq!(saved(&left, first.durable), [vec![(9, true)], vec![]]);
        let units = first.filled[0].1;
        let plan = (lends, Ends::Refuted, true);
        let second = lent_over(&left, (units, &old), plan, LATER);
        assert!(
            matches_the_old_chunks(&second, &old),
            "{name}: premise: each lent chunk has other bytes than the old chunk and its crc32c"
        );
        let third = opened(&second.left, TRUSTED, &[Step::Get(9), Step::Get(NEW)]);
        let nine = served_as(&third.ran.served[0], &second.cut, (&old, &second.payload));
        assert_eq!(
            (second.seen, (third.counts.0, nine)),
            (
                held_back(0, units, lends == Lends::Opened),
                (1, (Fetched::Complete, WIDE, vec!["old"; 5]))
            ),
            "{name}: the load under the later reading left object 9 out, no write command left \
             ahead of a counted piece and the old extent kept its bytes; then the load under the \
             earlier reading installed object 9 and serves it whole"
        );
        assert_eq!(third.ran.served[1], missing(NEW), "{name}");
    }
}

const CUT_OBJECTS: u8 = 48;

type Row = (u8, (u64, u32));

fn two_unit_cut(wide_one: Option<u8>) -> (Left, Vec<Row>) {
    let capturing = crate::storage::session_at(3, 0);
    let bytes = |n: u8| match wide_one == Some(n) {
        true => wide(n),
        false => content(n, n),
    };
    let (a, _) = tenure_replacing(capturing, CUT_OBJECTS, bytes, None);
    let rows = checkpoint_entries(&storage(1), &a.media, (shard(), a.named));
    let row = |entry: &crate::storage::CaptureEntry| {
        let n = (1..=CUT_OBJECTS).find(|&n| object_key(n) == entry.key);
        let locator = ExtentLocator::from_bits(entry.extents[0]);
        let units = (locator.start_unit(), locator.len_units());
        (n.expect("an object of the cut"), units)
    };
    let order = rows.iter().map(row).collect();
    let store = crate::storage::warm_sim::shard_store(a.named, false);
    (((store, a.media), own_holds()), order)
}

#[test]
fn a_fill_over_the_units_of_an_entry_in_a_lost_checkpoint_unit_is_refused_until_the_slot_s_replacement_and_the_old_object_reads_whole()
 {
    let _wide = WideCaps::hold();
    let entries = crate::failover::records::UNIT_ENTRIES as usize;
    let (_, order) = two_unit_cut(None);
    assert!(
        order.len() == usize::from(CUT_OBJECTS) && order.len() > entries,
        "premise: the cut's second data unit holds an entry: {order:?}"
    );
    let lowest = order[entries..].iter().min_by_key(|row| row.1.0);
    let (n, _) = *lowest.expect("an entry of the second data unit");
    let old = wide(n);
    for lends in [Lends::Confirming, Lends::Opened] {
        let name = format!("the second start lends while {lends:?}");
        let (left, order) = two_unit_cut(Some(n));
        let second_unit = &order[entries..];
        let found = second_unit.iter().find(|row| row.0 == n);
        let units = found.map_or((0, 0), |row| row.1);
        assert!(
            units.1 > 1 && second_unit.iter().all(|row| row.1.0 >= units.0),
            "{name}: premise: the second data unit holds the wide object's entry, and no other \
             entry of that unit lies below its units: {second_unit:?}"
        );
        let named = shard_record(&left.0.0).checkpoint;
        let slot = named.expect("the record names a checkpoint").slot;
        let unit = layout().prefix_unit(slot, 2);
        let unit = unit.expect("the slot's second data unit") * IO_UNIT as u64;
        let plan = (lends, Ends::Refuted, true);
        let second = {
            let _lost = lose_unit(unit);
            lent_over(&left, (units, &old), plan, TRUSTED)
        };
        let third = opened(&second.left, TRUSTED, &[Step::Get(n), Step::Get(NEW)]);
        let (_, outcome, bytes) = &third.ran.served[0];
        let refused = Lent {
            installed: entries as u64,
            reserved: Some(FillReserveError::Bootstrapping),
            log_open: lends == Lends::Opened,
            last: (0, true),
            ..Lent::default()
        };
        assert_eq!(
            (second.seen, (third.counts.0, *outcome, *bytes == old)),
            (refused, (u64::from(CUT_OBJECTS), Fetched::Complete, true)),
            "{name}: the load installed the first data unit's entries alone and the volume \
             refused the FILL's reservation; then the load that reads both data units installed \
             object {n} and serves it whole"
        );
        assert_eq!(third.ran.served[1], missing(NEW), "{name}");
    }
}

#[test]
fn units_an_open_under_a_refused_clock_left_free_carry_a_fill_judged_by_its_own_pair() {
    for (present, trusted) in [(false, false), (false, true), (true, false), (true, true)] {
        let (left, first) = absent_volume();
        let later = if present { TRUSTED } else { UNTRUSTED };
        let second = opened(&left, UNTRUSTED, &[Step::Reads(later), Step::Fill(11)]);
        let (_, units, pair) = second.ran.filled[0];
        let freed = first.filled.iter().any(|fill| fill.1 == units);
        assert!(freed, "object 11 took units the open left free: {units:?}");
        assert_eq!(pair != (0, 0), present, "object 11's pair");
        let durable = saved(&second.left, second.ran.durable);
        assert_eq!(durable, [vec![(9, false)], vec![(11, present)]]);
        let reading = if trusted { TRUSTED } else { UNTRUSTED };
        let steps = [Step::Get(9), Step::Get(10), Step::Get(11)];
        let third = restart(&second.left, reading, &steps);
        let name = format!("object 11's pair present {present}, the third clock trusted {trusted}");
        let seen = third.map(|opened| (opened.counts.0, opened.resident, opened.ran.served));
        let eleven = match present {
            true => (11, Fetched::Complete, content(11, 11)),
            false => missing(11),
        };
        let expected = match present && !trusted {
            true => Err(clocked()),
            false => Ok((
                u64::from(present),
                usize::from(present),
                vec![missing(9), missing(10), eleven],
            )),
        };
        assert_eq!(seen, expected, "{name}");
    }
}

#[test]
fn an_invalidate_s_removal_holds_through_an_open_under_a_refused_clock_and_a_refill() {
    for (present, trusted) in [(false, false), (false, true), (true, true)] {
        let (left, ran) = fresh(UNTRUSTED, &[Step::Fill(9), Step::Cut, Step::Invalidate(9)]);
        assert_eq!(saved(&left, ran.durable), [vec![(9, false)], vec![]]);
        let later = if present { TRUSTED } else { UNTRUSTED };
        let steps = [
            Step::Get(9),
            Step::Reads(later),
            Step::Refill(9),
            Step::Get(9),
        ];
        let second = opened(&left, UNTRUSTED, &steps);
        let refilled = (9, Fetched::Complete, content(9, 0x99));
        assert_eq!(second.counts, (0, 0, 0, 0));
        assert_eq!(second.ran.served, [missing(9), refilled.clone()]);
        let durable = saved(&second.left, second.ran.durable);
        assert_eq!(durable, [vec![(9, false)], vec![(9, present)]]);
        let reading = if trusted { TRUSTED } else { UNTRUSTED };
        for lost in [false, true] {
            REPLAY_PLANT.with(|plant| plant.set(lost.then_some(ReplayPlant::NoExclusion)));
            let third = restart(&second.left, reading, &[Step::Get(9)]);
            REPLAY_PLANT.with(|plant| plant.set(None));
            let third = third.unwrap_or_else(|held| panic!("the restart held: {held:?}"));
            let name = format!(
                "the refill's pair present {present}, the third clock trusted {trusted}, the removal \
                 lost {lost}"
            );
            let expected = if present {
                refilled.clone()
            } else {
                missing(9)
            };
            assert_eq!(third.ran.served, [expected], "{name}");
            let counts = (u64::from(present), u64::from(!present), 0, u64::from(lost));
            assert_eq!(
                third.counts, counts,
                "{name}: the entries installed, omitted, expired and superseded in the slot"
            );
        }
    }
}

/// The earliest bound of [`TRUSTED`], the reading of tenure W's FILL.
const T: u64 = crate::storage::portable::scripted::TEST_EARLIEST;

/// Tenure A's reading, ten seconds past W's and as wide: its earliest bound lies past the deadline W's FILL stores.
const LATER: Reading = Reading {
    earliest: T + 10_000_000_000,
    latest: T + 10_002_000_000,
    trust: Trust::Trusted,
};

/// Tenure B's reading: LATER widened by 2 ms below, so its earliest bound lies 1 ms below the deadline W's FILL
/// stores.
const WIDER: Reading = Reading {
    earliest: T + 9_998_000_000,
    latest: T + 10_002_000_000,
    trust: Trust::Trusted,
};

/// The live deadline of W's FILL in monotonic nanoseconds, at the ten-second boundary where the stored lifetime
/// truncates to 9,999 ms.
const LIVE_NS: u64 = 10_000_000_000;

/// The monotonic sample of every read of the test platform's clock in these cases.
const SAMPLE: Option<u64> = Some(1);

/// The returned `SuffixRecord` represents the REMOVE that expiry writes for object 9's entry in W's named checkpoint.
fn expiring_nine() -> (Filled, Option<NamedCheckpoint>, SuffixRecord) {
    let (filled, entry, named) = staged_over(warm_volume_certified(0), |mut stage| {
        let fill = (9, &content(9, 9)[..], false);
        let filled = fill_then_publish_until(&mut stage, fill, LIVE_NS, (policy(), Lands::Cut));
        assert_eq!(filled.fill, Some(Ok(())));
        assert!(filled.published_after >= 1, "W's cut holds object 9");
        let on_helper = |thread: &Option<String>| {
            (thread.as_deref()).is_some_and(|name| name.starts_with("recovery-"))
        };
        assert!(
            filled.encoded_on.len() as u64 == filled.published
                && filled.encoded_on.iter().all(on_helper),
            "each of W's {} Publishes encoded on a recovery helper: {:?}",
            filled.published,
            filled.encoded_on
        );
        let named = shard_record(&stage.store)
            .checkpoint
            .expect("W's record names a checkpoint");
        let entries = checkpoint_entries(stage.storage, &stage.media, (shard(), named));
        let entry = entries.into_iter().find(|entry| entry.key == object_key(9));
        (filled, entry.expect("W's checkpoint holds object 9"), named)
    });
    assert_eq!(
        filled.pair,
        Some((T + 9_999_000_000, 9_999)),
        "W's stored pair"
    );
    let extent = |bits: &u64| {
        let locator = ExtentLocator::from_bits(*bits);
        (locator.start_unit(), locator.len_units())
    };
    assert_eq!(
        (
            AllocationId::of_record_tag(entry.allocation).slot_index(),
            entry.extents.iter().map(extent).collect::<Vec<_>>(),
            (entry.deadline_ns, entry.lifetime_ms),
        ),
        (
            filled.slot.unwrap(),
            vec![filled.units.unwrap()],
            filled.pair.unwrap()
        ),
        "object 9's entry in W's checkpoint"
    );
    (filled, Some(named), expiry_of(&entry))
}

fn load_counts(stage: &Stage<'_>) -> (u64, u64, u64, u64) {
    let warm = stage.owner.as_ref().unwrap().recovery_report().warm;
    (
        warm.installed,
        warm.omitted,
        warm.expired,
        warm.slot_superseded,
    )
}

fn slot_resident(storage: &Storage<TestPlatform>, slot: usize) -> bool {
    let (state, _) = (storage.slot_state(SlotIndex(slot)))
        .unwrap_or_else(|| panic!("slot {slot} cannot be read"));
    state == SlotState::Resident
}

/// Tenure A's load under [`LATER`] omits W's entry of object 9, of slot `slot` over the run `run` with the
/// stored pair `pair`: `Recovery::deadline` and `Recovery::retained` answer `Expired`, the slot is not
/// resident, no slot holds the run and one free run holds it, the four objects of the fixture's cut are resident, and
/// the warm load counts object 9's entry as `expired` under [`LATER`].
fn omitted_at_a(stage: &Stage<'_>, (slot, run, pair): (usize, (u64, u32), (u64, u32))) {
    let storage = stage.storage;
    let expired = Err(Withheld::Expired);
    assert_eq!(
        pair_verdicts(storage, (&LATER, SAMPLE), pair),
        [expired, expired]
    );
    let holders = Holders::of(storage);
    assert!(
        !slot_resident(storage, slot),
        "object 9's slot {slot} at A's load"
    );
    assert_eq!(
        holders.of_run(run),
        Vec::<u32>::new(),
        "the run {run:?} at A's load"
    );
    assert!(holders.free(run), "the run {run:?} at A's load");
    assert!(
        holders.conserved() && holders.extent_count() == 4,
        "{holders:?}"
    );
    assert_eq!(residents(storage), 4);
    assert_eq!(load_counts(stage), (4, 0, 1, 0));
}

#[test]
fn the_recovery_line_prints_one_expired_entry_apart_from_no_omitted_one() {
    let (w, _, _) = expiring_nine();
    let (nine, run, pair) = (w.slot.unwrap(), w.units.unwrap(), w.pair.unwrap());
    let lines = staged_reading_on(w.volume, w.registry, LATER, |staged| {
        let mut stage = staged.unwrap_or_else(|short| panic!("A ended short of Live: {short:?}"));
        omitted_at_a(&stage, (nine, run, pair));
        let (served, ()) = gets_over(&mut stage, &[1, 2], || ());
        let complete = |(_, fetched, _): &(u8, Fetched, Vec<u8>)| *fetched == Fetched::Complete;
        assert!(served.iter().all(complete), "{served:?}");
        stage.rounds.lines()
    });
    let [line] = &lines[..] else {
        panic!("one line a tenure: {lines:?}");
    };
    let counts = " installed 4 omitted 0 expired 1 failed-units 0 ";
    assert!(line.contains(counts), "{line}");
}

/// `Recovery::retained` treats the pair's expiration deadline as inclusive.
fn retained_withholds_from_the_deadline(storage: &Storage<TestPlatform>, pair: (u64, u32)) {
    let expired = Err(Withheld::Expired);
    let from = |earliest| Reading {
        earliest,
        latest: earliest + 2_000_000,
        trust: Trust::Trusted,
    };
    assert_eq!(
        pair_verdicts(storage, (&from(pair.0), SAMPLE), pair),
        [expired, expired],
        "a reading whose earliest bound is the deadline"
    );
    assert_eq!(
        pair_verdicts(storage, (&from(pair.0 - 1), SAMPLE), pair),
        [expired, Ok(0)],
        "a reading whose earliest bound lies a nanosecond below the deadline"
    );
}

/// A fill over an expired, omitted entry's units supersedes the entry at a later load that alone would keep it.
/// Tenure W FILLs object 9 with a live deadline of ten seconds, and its cut holds the entry with the stored pair
/// `(T + 9.999 s, 9,999 ms)`. Its restart, tenure A, loads under a reading whose earliest bound lies past that
/// deadline: `Recovery::retained` answers `Expired`, so the load omits the entry and leaves its run free. A FILLs
/// object 10, which takes the run in another slot and lands in A's certified suffix, whose one certified block holds
/// one record: the INSERT of object 10 under A's session with the run as its one extent. A publishes no checkpoint,
/// so A's restart, tenure B, loads W's checkpoint again, with object 9's entry, under a reading whose earliest bound
/// lies below the deadline: `Recovery::retained` keeps the pair at second 0. The replay supersedes the entry by the
/// INSERT's claim on its units (`Patch::fate`), so B installs five entries, omits none, supersedes one and holds the
/// run under object 10's slot alone; GET 10 returns object 10's bytes, GET 9 misses, objects 1 to 4 hit, and the
/// tables hold five extents with every unit held or free once.
///
/// Controls, each a scratch change: the unit term of `Patch::fate` read false fails B's bring-up with
/// `Unloadable(Overlap)`, and `ReplayPlant::DropInserts` set around B's load fails B's counts at `(5, 0, 0)`.
#[test]
fn a_fill_over_an_expired_omitted_entry_s_units_supersedes_it_at_a_load_that_alone_would_keep_it() {
    let (w, named, _) = expiring_nine();
    let (nine, run, pair) = (w.slot.unwrap(), w.units.unwrap(), w.pair.unwrap());
    let a = staged_reading_on(w.volume, w.registry, LATER, |staged| {
        let mut stage = staged.unwrap_or_else(|short| panic!("A ended short of Live: {short:?}"));
        omitted_at_a(&stage, (nine, run, pair));
        retained_withholds_from_the_deadline(stage.storage, pair);
        let fill = (10, &content(10, 10)[..], false);
        fill_then_publish(&mut stage, fill, policy_every(20_000_000), Lands::Certified)
    });
    assert_eq!((a.fill, a.absent, a.published), (Some(Ok(())), 0, 0));
    let ten = a.slot.unwrap();
    assert_ne!(ten, nine, "object 10's FILL holds another slot");
    assert_eq!(a.units, Some(run), "object 10's FILL took the run");
    let record = shard_record(&a.volume.0);
    assert_eq!(
        record.checkpoint, named,
        "the record still names W's checkpoint"
    );
    let last = *record.ancestry.as_slice().last().expect("A's suffix");
    assert_eq!(last.certified, last.start + 1, "{last:?}");
    let certified = range_records(
        &a.volume.1.borrow(),
        last.session,
        last.start..last.certified,
    );
    let [SuffixRecord::Insert(entry)] = &certified[..] else {
        panic!("A's certified blocks hold {certified:?}");
    };
    let extent = |bits: &u64| {
        let locator = ExtentLocator::from_bits(*bits);
        (locator.start_unit(), locator.len_units())
    };
    assert_eq!(
        (
            entry.key,
            entry.session,
            AllocationId::of_record_tag(entry.allocation).slot_index()
        ),
        (object_key(10), last.session, ten)
    );
    assert_eq!(entry.extents.iter().map(extent).collect::<Vec<_>>(), [run]);
    let served = staged_reading_on(a.volume, a.registry, WIDER, |staged| {
        let mut stage = staged.unwrap_or_else(|short| panic!("B ended short of Live: {short:?}"));
        let storage = stage.storage;
        let verdicts = pair_verdicts(storage, (&WIDER, SAMPLE), pair);
        assert_eq!(verdicts, [Err(Withheld::Expired), Ok(0)]);
        assert_eq!(load_counts(&stage), (5, 0, 0, 1));
        assert!(
            !slot_resident(storage, nine),
            "object 9's slot before the GETs"
        );
        assert_eq!(Holders::of(storage).of_run(run), [ten as u32]);
        let (served, (nine_held, ten_held, count, holders)) =
            gets_over(&mut stage, &[1, 2, 3, 4, 9, 10], || {
                let held = |slot| slot_resident(storage, slot);
                (
                    held(nine),
                    held(ten),
                    residents(storage),
                    Holders::of(storage),
                )
            });
        assert!(!nine_held, "object 9's slot after the GETs");
        assert!(ten_held, "object 10's slot after the GETs");
        assert_eq!(count, 5, "the residents after the GETs");
        assert_eq!(holders.of_run(run), [ten as u32], "{holders:?}");
        assert!(
            holders.conserved() && holders.extent_count() == 5,
            "{holders:?}"
        );
        served
    });
    assert_eq!(served, reuse_served());
}

/// The outcome and the bytes of a GET of each of `keys` over `stage`, one GET at a time.
fn gets_over<T>(
    stage: &mut Stage<'_>,
    keys: &[u8],
    mut at_end: impl FnMut() -> T,
) -> (Vec<(u8, Fetched, Vec<u8>)>, T) {
    let mut gets = GetRun::new(keys);
    let mut ended = None;
    let served = stage.serve(
        |rounds, _, stop| {
            if ended.is_none() && gets.turn(rounds) {
                ended = Some(at_end());
                stop.store(true, Ordering::Release);
            }
        },
        |_: &mut TestOwner<'_>, _| {},
    );
    assert_eq!(served.exit, Exit::Stopped);
    (gets.done, ended.expect("every GET ended"))
}

/// What tenure B of [`an_expired_omitted_entry_a_later_load_keeps_reads_expired_and_its_retirement_frees_its_run_once`]
/// saw after its GETs: whether object 9's slot was resident and the tables then, the first expiry step's removal and
/// the second's, holder snapshots around the second step, and on the following turn whether the slot was resident,
/// the resident count and the tables, with what every service pass returned.
struct Retired {
    after_gets: (bool, Holders),
    first: Option<Commit>,
    uncertified: (ServiceReport, Holders),
    second: Option<Commit>,
    /// The suffix session and head LSN sampled before the first expiry step, with the durable prefix sampled when the
    /// run first reads free and unheld.
    removal: (u64, u64, Option<u64>),
    suffix_blocks: Vec<(u64, Vec<SuffixRecord>)>,
    turns: u32,
    before: Holders,
    after: Holders,
    last: (bool, usize, Holders),
    serviced: usize,
    reclaimed_bytes: usize,
}

/// Tenure B's GETs of objects 1 to 4 and 9 under capturing duties, then the retirement of object 9's entry in slot
/// `nine` over `run`. After the GETs end and the open reaches `Opened`, one turn runs one expiry step and one service
/// pass and reads the tables; each later turn seals
/// the open block, runs one certification pass and one service pass and reads the tables, until the run reads free
/// and unheld or 400 turns ran; then a second step runs, and one more turn with its own passes.
fn retired_after_gets(
    stage: &mut Stage<'_>,
    nine: usize,
    run: (u64, u32),
) -> (Vec<(u8, Fetched, Vec<u8>)>, Retired) {
    let mut duties = capture_duties_under(stage, policy_every(20_000_000));
    let storage = stage.storage;
    let media = stage.media.clone();
    let mut gets = GetRun::new(&[1, 2, 3, 4, 9]);
    let (got, ended) = (Cell::new(false), Cell::new(false));
    let step = || {
        let mut budget = WorkBudget::new(1 << 20);
        (storage.expire_step(&mut budget))
            .expect("an expiry step")
            .commit
    };
    let returned = |holders: &Holders| holders.free(run) && holders.of_run(run).is_empty();
    let (mut serviced, mut reclaimed_bytes) = (0, 0);
    let mut pass = |certified: bool| {
        if certified {
            (storage.with_suffix(|log| log.flush_due(u64::MAX))).expect("a live suffix");
            let certify = storage.certify(&mut WorkBudget::new(1 << 12));
            assert!(certify.is_ok(), "a certification pass: {certify:?}");
        }
        let report = (storage.service(&mut WorkBudget::new(1 << 12))).expect("a service pass");
        serviced += report.serviced;
        reclaimed_bytes += report.reclaimed_bytes;
        report
    };
    let (mut first, mut second, mut turns) = (None, None, 0);
    let (mut opened_at, mut durable_at_return, mut uncertified) = (None, None, None);
    let mut returned_units = None;
    let (mut after_gets, mut before, mut after, mut last) = (None, None, None, None);
    let (served, _) = stage.serve_until(
        |rounds, _, stop| {
            if !got.get() && gets.turn(rounds) {
                got.set(true);
            }
            if ended.get() {
                stop.store(true, Ordering::Release);
            }
        },
        |owner, now| {
            let exit = duties.turn(owner, now);
            if !got.get() || ended.get() {
                return exit;
            }
            after_gets.get_or_insert_with(|| (slot_resident(storage, nine), Holders::of(storage)));
            if first.is_none() {
                if duties.open == Open::Opened {
                    opened_at = (storage.with_suffix(|log| {
                        let recorded = log.recorded();
                        (recorded.session, recorded.start, log.head())
                    }))
                    .ok();
                    first = Some(step());
                    uncertified = Some((pass(false), Holders::of(storage)));
                }
            } else if second.is_none() {
                turns += 1;
                pass(true);
                let holders = Holders::of(storage);
                let freed = returned(&holders);
                if freed {
                    durable_at_return = storage.with_suffix(|log| log.durable()).ok();
                    let start = opened_at.map(|(_, start, _)| start);
                    returned_units = durable_at_return.zip(start).map(|(durable, start)| {
                        let media = media.borrow();
                        (start..durable)
                            .map(|at| {
                                let unit = block_unit(at) as usize * IO_UNIT;
                                (at, media[unit..unit + IO_UNIT].to_vec())
                            })
                            .collect::<Vec<_>>()
                    });
                }
                if freed || turns == 400 {
                    before = Some(holders);
                    second = Some(step());
                    after = Some(Holders::of(storage));
                }
            } else {
                pass(true);
                last = Some((
                    slot_resident(storage, nine),
                    residents(storage),
                    Holders::of(storage),
                ));
                ended.set(true);
            }
            exit
        },
    );
    assert_eq!(served.exit, Exit::Stopped);
    let (session, _, lsn) = opened_at.expect("the suffix log read at the first step");
    let suffix_blocks = (returned_units.into_iter().flatten())
        .map(|(at, unit)| (at, block_records_at(&unit, 0, session, at)))
        .collect();
    let retired = Retired {
        after_gets: after_gets.expect("the GETs ended"),
        first: first.expect("the open reached Opened"),
        uncertified: uncertified.expect("the open reached Opened"),
        second: second.expect("the turns ended"),
        removal: (session, lsn, durable_at_return),
        suffix_blocks,
        turns,
        before: before.expect("the turns ended"),
        after: after.expect("the turns ended"),
        last: last.expect("one more turn ran"),
        serviced,
        reclaimed_bytes,
    };
    (gets.done, retired)
}

/// An expired, omitted entry that a later load keeps reads expired, and its retirement frees its run once. Tenure W
/// FILLs object 9 with a live deadline of ten seconds, and its restart, tenure A, omits the entry under a reading
/// past the deadline and FILLs nothing. A's restart, tenure B, loads W's checkpoint again under a reading whose
/// earliest bound lies below the deadline; no record supersedes the entry and `Recovery::retained` keeps its pair at
/// second 0, which every sample reads expired. B installs five entries and holds the run under object 9's slot alone,
/// GET 9 misses while the slot stays resident, and objects 1 to 4 hit. B runs capturing duties, so its suffix
/// records the removal: one expiry step removes object 9. In that turn, before the first certification pass, a
/// service pass releases zero anchors, returns zero obligations and counts one held slot, and object 9's slot alone
/// holds the run. The pass reports zero slots awaiting the journal, so the anchor holds the slot. Later turns seal the
/// open block, run
/// `Storage::certify` and `Storage::service`, and return the run within 400 turns. A second step then removes nothing:
/// the slot is not resident, the run is free and no slot holds it, four objects are resident, the tables hold four
/// extents with every unit held or free once before and after the second step, and the service returned one
/// obligation, the run's bytes.
///
/// Control, a scratch change: both `!expired` checks of the lookup read true, and GET 9 returns `Complete`.
#[test]
fn an_expired_omitted_entry_a_later_load_keeps_reads_expired_and_its_retirement_frees_its_run_once()
{
    let _never = caller_never_maintains(
        "object 9's slot stays resident through the GETs, until the case's own expiry step removes it",
    );
    let (w, named, removal) = expiring_nine();
    let (nine, run, pair) = (w.slot.unwrap(), w.units.unwrap(), w.pair.unwrap());
    let a = staged_reading_on(w.volume, w.registry, LATER, |staged| {
        let mut stage = staged.unwrap_or_else(|short| panic!("A ended short of Live: {short:?}"));
        omitted_at_a(&stage, (nine, run, pair));
        retained_withholds_from_the_deadline(stage.storage, pair);
        let served = stage.serve(|_, _, stop| stop.store(true, Ordering::Release), |_, _| {});
        assert_eq!(served.exit, Exit::Stopped);
        (
            (stage.store.clone(), stage.media.clone()),
            stage.registry.clone(),
        )
    });
    let record = shard_record(&a.0.0);
    assert_eq!(
        record.checkpoint, named,
        "the record still names W's checkpoint"
    );
    let (served, looked_up, retired) = staged_reading_on(a.0, a.1, WIDER, |staged| {
        let mut stage = staged.unwrap_or_else(|short| panic!("B ended short of Live: {short:?}"));
        let storage = stage.storage;
        let verdicts = pair_verdicts(storage, (&WIDER, SAMPLE), pair);
        assert_eq!(verdicts, [Err(Withheld::Expired), Ok(0)]);
        assert_eq!(load_counts(&stage), (5, 0, 0, 0));
        assert!(
            slot_resident(storage, nine),
            "object 9's slot before the GETs"
        );
        assert_eq!(held_pair(storage, nine), pair, "B's restored pair");
        let holders = Holders::of(storage);
        assert_eq!(holders.of_run(run), [nine as u32]);
        assert!(
            holders.conserved() && holders.extent_count() == 5,
            "{holders:?}"
        );
        let looked_up = (storage.register().expect("a registration"))
            .lookup(&object_key(9), 2, &mut WorkBudget::new(1024))
            .map(drop);
        let (served, retired) = retired_after_gets(&mut stage, nine, run);
        (served, looked_up, retired)
    });
    assert_eq!(served, served_after_the_fill(None));
    assert_eq!(
        looked_up,
        Err(LookupError::Expired),
        "B's lookup of object 9"
    );
    let (held, holders) = &retired.after_gets;
    assert!(*held, "object 9's slot after the GETs");
    assert_eq!(holders.of_run(run), [nine as u32]);
    assert!(
        holders.conserved() && holders.extent_count() == 5,
        "{holders:?}"
    );
    assert!(
        matches!(retired.first, Some(Commit::Evicted { victim, .. }) if victim.slot_index() == nine),
        "the first expiry step removed object 9: {:?}",
        retired.first
    );
    let (report, holders) = &retired.uncertified;
    let expected = ServiceReport {
        released: 0,
        serviced: 0,
        held: 1,
        awaiting_journal: 0,
        ..*report
    };
    assert_eq!(
        *report, expected,
        "the service pass ahead of any certification: {holders:?}"
    );
    assert!(
        !holders.free(run) && holders.of_run(run) == [nine as u32],
        "{holders:?}"
    );
    assert!(
        holders.conserved() && holders.extent_count() == 5,
        "the tables after the service pass ahead of any certification: {holders:?}"
    );
    for holders in [&retired.before, &retired.after] {
        assert!(
            holders.free(run) && holders.of_run(run).is_empty(),
            "the run still reads held after {} turns: {holders:?}",
            retired.turns
        );
        assert!(
            holders.conserved() && holders.extent_count() == 4,
            "{holders:?}"
        );
    }
    let (_, lsn, durable) = retired.removal;
    assert!(
        durable.is_some_and(|durable| durable > lsn),
        "the REMOVE's block at {lsn} was durable when the run returned: {durable:?}"
    );
    assert_eq!(
        retired.suffix_blocks,
        [(lsn, vec![removal])],
        "each durable block of B's suffix by LSN: the REMOVE of object 9's checkpoint identity is the one record"
    );
    assert_eq!(
        retired.second, None,
        "the second expiry step removed nothing"
    );
    let (held, residents, holders) = &retired.last;
    assert_eq!(
        (*held, *residents),
        (false, 4),
        "object 9's slot and the residents at the end"
    );
    assert!(
        holders.conserved() && holders.free(run) && holders.of_run(run).is_empty(),
        "{holders:?}"
    );
    assert_eq!(
        (retired.serviced, retired.reclaimed_bytes),
        (1, run.1 as usize * IO_UNIT)
    );
}

/// The FILL's live deadline is the monotonic tick 1, which the test platform's sample has reached, so `publish_fill`
/// returns `Expired`; the certified landing ends the tenure before block sealing.
#[test]
fn a_certified_landing_stops_on_a_refused_fill() {
    let filled = staged_over(warm_volume_certified(0), |mut stage| {
        let fill = (9, &content(9, 9)[..], false);
        let lands = (policy_every(20_000_000), Lands::Certified);
        fill_then_publish_until(&mut stage, fill, 1, lands)
    });
    assert_eq!(filled.fill, Some(Err(FillPublishError::Expired)));
    assert_eq!((filled.units, filled.pair), (None, None));
}

/// A body one byte past one extent's payload, behind object 9's four metadata bytes.
fn past_one_extent() -> Vec<u8> {
    [
        &object_key(9)[..4],
        &vec![9; EXTENT_PAYLOAD as usize + 1][..],
    ]
    .concat()
}

/// Duties built with a capture policy refuse a storage that carries a sequence arena, before the tenure serves:
/// `capturing` returns the duties with no policy and the cause `SequenceArena`, and the tenure's owner was never
/// served.
#[test]
fn capturing_duties_refuse_a_storage_with_a_sequence_arena() {
    staged_fresh_on(fresh_store(), sequence_storage, |stage| {
        let Err(refused) = capturing_over(&stage, policy()) else {
            panic!("the duties admitted a storage with a sequence arena");
        };
        assert_eq!(refused.cause, CaptureRefusal::SequenceArena);
        assert!(
            refused.duties.capture.is_none(),
            "the duties keep no policy"
        );
        assert!(stage.owner.is_some(), "no serve took the owner");
    });
}

/// Duties built with a capture policy refuse a storage that holds no index: `capturing` returns the duties with no
/// policy and the cause `NoIndex`, and the store's record names no checkpoint. The admission refuses `NoIndex`
/// for a capture policy over such a storage whatever its budget, behind a sequence arena's refusal, and the same
/// policy over an indexed storage passes.
#[test]
fn capturing_duties_refuse_a_storage_with_no_index_and_name_no_checkpoint() {
    let storage = crate::storage::owner_fixture::unindexed(8);
    assert_eq!(storage.index_key_pair(), None, "premise: no index");
    assert!(!storage.has_sequence_arena(), "premise: no arena");
    let store = fresh_store();
    let client = Client::open(store.clone(), MemLog::default()).unwrap();
    let gates = (
        &HostGate::qualified(),
        crate::failover::reconcile::StandbyGate::qualified(),
    );
    let lane = Lane::inline(client, &storage);
    let duties = Duties::new(gates, lane, records(), None, bounds(), periods());
    let Err(refused) = duties.capturing(policy(), EngineBudget::unlimited()) else {
        panic!("the duties admitted a storage with no index");
    };
    assert_eq!(refused.cause, CaptureRefusal::NoIndex);
    assert!(
        refused.duties.capture.is_none(),
        "the duties keep no policy"
    );
    assert_eq!(shard_record(&store).checkpoint, None);

    let budget = EngineBudget::unlimited;
    let of = |arena, indexed| CaptureRefusal::of(&policy(), budget(), (arena, indexed));
    assert_eq!(of(false, false), Some(CaptureRefusal::NoIndex));
    assert_eq!(of(true, false), Some(CaptureRefusal::SequenceArena));
    assert_eq!(of(false, true), None);
}

/// On a storage with no sequence arena, a FILL whose body passes `EXTENT_PAYLOAD` bytes refuses
/// `Layout(MultipleExtents)` even under a body cap past it, and the capturing tenure publishes its other FILLs and
/// restarts warm: the restart serves object 9.
#[test]
fn a_fill_past_one_extent_refuses_and_the_capturing_tenure_restarts_warm() {
    let filled = staged_fresh_on(fresh_store(), wide_storage, |mut stage| {
        let large = past_one_extent();
        let refused = reserve_at(
            stage.storage,
            &object_key(8),
            CacheVersion(0),
            4,
            large.len() - 4,
        );
        assert!(
            matches!(
                refused,
                Err(FillReserveError::Layout(LayoutError::MultipleExtents {
                    extents: 2
                }))
            ),
            "{:?}",
            refused.err()
        );
        fill_then_publish(
            &mut stage,
            (9, &content(9, 9), false),
            policy(),
            Lands::ColdCut,
        )
    });
    assert_eq!(filled.fill, Some(Ok(())));
    let served = served_after_restart_on(filled.volume, filled.registry, wide_storage, &[9, 8]);
    assert_eq!(
        served,
        [
            (9, Fetched::Complete, content(9, 9)),
            (8, Fetched::Missing, Vec::new())
        ]
    );
}

/// Control (planted: `capturing` admits the sequence arena): a FILL whose body passes `EXTENT_PAYLOAD` bytes is
/// admitted as two extents (`FillAttempt::reserve_storage` through `reserve_sequence`, as a wire PUT's
/// `promise_storage`), publishes as a sequence member, and the capture walk copies both extents into the cut
/// (`capture_entry_into`). The tenure's restart refuses the warm load `Unrestorable`, since the warm installer
/// restores entries of one extent only (`warm::convert`), and holds short of `Live`. A FILL of one extent on the
/// same storage restarts and serves, so the refusal is the two extents'.
#[test]
fn a_planted_arena_publishes_a_cut_of_two_extents_its_own_restart_refuses() {
    let large = past_one_extent();
    let Decision::Admit(admitted) =
        sequence_storage().decide_admission(Some(4), Some(large.len() - 4))
    else {
        panic!("the storage admits a body one byte past one extent's payload");
    };
    assert_eq!(admitted.extents(), 2);
    ADMIT_ARENA.with(|admit| admit.set(true));
    for payload in [content(9, 9), large] {
        let two = payload.len() - 4 > EXTENT_PAYLOAD as usize;
        let filled = staged_fresh_on(fresh_store(), sequence_storage, |mut stage| {
            fill_then_publish(&mut stage, (9, &payload, false), policy(), Lands::ColdCut)
        });
        assert_eq!(filled.fill, Some(Ok(())), "two extents {two}");
        if !two {
            let served =
                served_after_restart_on(filled.volume, filled.registry, sequence_storage, &[9]);
            assert_eq!(served, [(9, Fetched::Complete, payload)]);
            continue;
        }
        let (store, media) = &filled.volume;
        let (exit, outcome) =
            restart_short_of_live((store, &filled.registry, media), sequence_storage);
        assert!(matches!(exit, Exit::Held { .. }), "{exit:?}");
        assert_eq!(outcome, Some(UNRESTORABLE));
    }
    ADMIT_ARENA.with(|admit| admit.set(false));
}

/// STORE-OFF-POLL: over a threaded lane and threaded recovery helpers, the pass's encode runs on a recovery helper
/// and every store request, the Publish's included, on the lane thread.
#[test]
fn the_encode_runs_on_a_helper_and_the_publish_on_the_lane_thread() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let store = Locked::of(&stage.store);
        let storage = stage.storage;
        let (encoded_on, threads) = std::thread::scope(|scope| {
            let lane = Lane::start(
                &HostGate::qualified(),
                scope,
                &mut Some(locked_client(&store)),
                storage,
                crate::storage::CpuSet::current().unwrap(),
            )
            .unwrap();
            let mut duties = Duties::new(
                (
                    &HostGate::qualified(),
                    crate::failover::reconcile::StandbyGate::qualified(),
                ),
                lane,
                records(),
                None,
                bounds(),
                periods(),
            )
            .capturing(policy(), EngineBudget::unlimited())
            .unwrap();
            let done = Cell::new(false);
            let (served, _) = stage.serve_until(
                |_, _, stop| {
                    if done.get() {
                        stop.store(true, Ordering::Release);
                    }
                },
                |owner, now| {
                    let exit = duties.turn(owner, now);
                    // The turn ends once the lane thread has landed every job it holds, so the stage's turn bound
                    // counts the steps of the open and the capture.
                    landed(&duties.lane);
                    let capture = duties.capture.as_ref().unwrap();
                    assert_eq!(
                        owner.lends_ahead(),
                        capture.published >= 1,
                        "a fill lends ahead from the commit of the tenure's Publish, and checks first before it"
                    );
                    done.set(capture.published == 1 && matches!(capture.pass, Pass::Idle));
                    exit
                },
            );
            assert_eq!(served.exit, Exit::Stopped);
            let encoded_on = duties.capture.as_ref().unwrap().encoded_on.clone();
            drop(duties.end());
            (encoded_on, store.threads())
        });
        let helper = encoded_on.expect("an encode ran");
        assert!(helper.starts_with("recovery-"), "{helper}");
        assert!(!threads.is_empty());
        assert!(
            threads
                .iter()
                .all(|name| name.as_deref() == Some("store-lane")),
            "{threads:?}"
        );
    });
}

/// A store whose next shard-record write after `armed` is raised takes `arm`, whose shard-record reads fail while
/// `blind` is raised, and whose volume-record reads return `relaid`'s layout while it holds one, as a store that
/// breaks the volume record's successor rule would.
#[derive(Clone)]
pub(super) struct Unanswered {
    pub(super) inner: Shared,
    pub(super) armed: Rc<Cell<bool>>,
    pub(super) arm: Arm,
    blind: Rc<Cell<bool>>,
    relaid: Rc<Cell<Option<crate::failover::records::Layout>>>,
}

impl Unanswered {
    pub(super) fn over(inner: &Shared, arm: Arm) -> Self {
        Self {
            inner: inner.clone(),
            armed: Rc::default(),
            arm,
            blind: Rc::default(),
            relaid: Rc::default(),
        }
    }
}

impl Store for Unanswered {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        if matches!(key, Key::Shard(_)) && self.blind.get() {
            return Err(Unavailable);
        }
        let read = self.inner.read(key)?;
        match (key, read, self.relaid.get()) {
            (Key::Volume(_), Some(item), Some(layout)) => {
                use crate::failover::records::Record;
                let mut volume = VolumeRecord::decode(&item.value).unwrap();
                volume.layout = layout;
                Ok(Some(Item {
                    value: volume.encode(),
                    ..item
                }))
            }
            (_, read, _) => Ok(read),
        }
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        if matches!(key, Key::Shard(_)) && self.armed.replace(false) {
            self.inner.0.borrow_mut().schedule(self.arm);
        }
        self.inner.write(key, write)
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.inner.namespace()
    }
}

pub(super) fn pass_slot(duties: &Duties<'_, impl Store, MemLog, TestPlatform>) -> Option<u32> {
    match &duties.capture.as_ref()?.pass {
        Pass::Writing { staged, .. } | Pass::Proving { staged, .. } => Some(staged.slot()),
        _ => None,
    }
}

/// QuarantineUntilBarrier: a Publish whose reply never arrives leaves its slot possibly named until the settling
/// Confirm over the next view's read commits, which quarantines the unanswered slot; the next pass reserves another
/// slot and publishes. The parked write then cannot commit over the moved version.
#[test]
fn an_unanswered_publish_keeps_its_slot_possibly_named_until_the_next_settling_write() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let store = Unanswered::over(&stage.store, Arm::Hold);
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
            bounds(),
            periods(),
        )
        .capturing(policy(), EngineBudget::unlimited())
        .unwrap();
        let mut slots = Vec::new();
        let mut unanswered = None;
        let mut unanswered_refusal = None;
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                let capture = duties.capture.as_ref().unwrap();
                if let Some(slot) = pass_slot(&duties)
                    && slots.last() != Some(&slot)
                {
                    slots.push(slot);
                    armed.set(slots.len() == 1);
                }
                if capture.abandoned == 1 && unanswered.is_none() {
                    unanswered_refusal = capture.refusal;
                    let possible = duties.here();
                    unanswered = Some((possible.slots(), duties.quarantine()));
                }
                ended.set(capture.published == 1 && matches!(capture.pass, Pass::Idle));
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let refusal = duties.capture.as_ref().unwrap().refusal;
        assert!(
            refusal.is_none(),
            "the second Publish succeeded: {refusal:?}"
        );
        assert_eq!(
            unanswered_refusal,
            Some(WriteRefused::Store(
                crate::storage::store::StoreError::Unknown
            ))
        );
        let (first, second) = (slots[0], slots[1]);
        assert_ne!(first, second, "the next stage reserves another slot");
        let (held, gauge) = unanswered.expect("the first Publish's reply never arrived");
        assert!(
            held.contains(&first),
            "the unanswered slot stays possibly named"
        );
        assert_eq!(gauge, Gauge::known(1, 3));
        let possible = duties.here();
        assert_eq!(possible.slots(), [second]);
        assert!(possible.quarantined().contains(&first));
        let released = stage.store.0.borrow_mut().release();
        assert_eq!(
            released,
            [Outcome::NotCommitted(Refusal::Condition)],
            "the one parked write, the first Publish, cannot commit over the moved version"
        );
        let named = shard_record(&stage.store).checkpoint.unwrap();
        assert_eq!(named.slot, second);
    });
}

/// LOAD-BEFORE-CHAIN behind a settling Confirm: a cold tenure publishes its checkpoint and opens its log, and its
/// second Publish, a higher capture in another slot, stays parked at the store with its outcome unknown. The
/// settling Confirm over the first checkpoint commits, so the parked Publish can no longer commit and the set
/// quarantines its slot. A step then loses its version to a record that names the parked Publish's exact
/// checkpoint, and the duties hold no read and no unsettled Publish. The View of that record stops the open: the
/// duties take no such record for their read, and no certification commits over it.
#[test]
fn a_cold_tenures_view_of_a_publish_its_settling_confirm_fenced_out_stops_the_open() {
    staged_fresh(fresh_store(), |mut stage| {
        let parked = Unanswered::over(&stage.store, Arm::Hold);
        let armed = Rc::clone(&parked.armed);
        let client = Client::open(parked, MemLog::default()).unwrap();
        // The ceiling lies past the run, so each pass starts for a publication that the case owes.
        let mut duties = Duties::new(
            (
                &HostGate::qualified(),
                crate::failover::reconcile::StandbyGate::qualified(),
            ),
            Lane::inline(client, stage.storage),
            records(),
            None,
            bounds(),
            periods(),
        )
        .capturing(
            policy_every(super::step_tests::NEVER),
            EngineBudget::unlimited(),
        )
        .unwrap();
        // Each job runs at the end of the turn that submitted it, so the turn sees a job before its store calls.
        duties.lane.inline_mut().defer();
        let (storage, store) = (stage.storage, stage.store.clone());
        let commits = || store.0.borrow().commit_count(&Key::Shard(shard()));
        let mut filling: Filling<'_> = None;
        let (mut cold, mut first, mut second, mut behind) = (None, None, None, None);
        let (mut unknown, mut settled, mut filled) = (false, None, None);
        let (mut planted, mut refused, mut held) = (None, None, None);
        let ended = Cell::new(false);
        let (served, _) = crate::host::serve::tests::inline(|| {
            stage.serve_until(
                |_, _, stop| {
                    if ended.get() {
                        stop.store(true, Ordering::Release);
                    }
                },
                |owner, now| {
                    // The storage's clock reads the turn's time, so the FILL's suffix block seals at its flush
                    // interval and the next step certifies it.
                    set_clock(storage, &[Some(now * 1_000)]);
                    cold.get_or_insert(owner.warm_layout().is_none());
                    let exit = duties.turn(owner, now);
                    let refusal = duties.capture.as_ref().unwrap().refusal;
                    unknown |= refusal == Some(WriteRefused::Store(StoreError::Unknown));
                    // The settling Confirm committed: the set names the first checkpoint alone.
                    let here = duties.set_here() && duties.settling.is_none();
                    if unknown && settled.is_none() && here {
                        let quarantined = duties.here().quarantined().to_vec();
                        let state = (duties.wrote.clone(), duties.unsettled.is_some());
                        settled = Some((state, quarantined, shard_record(&store).checkpoint));
                    }
                    if settled.is_some() && filled.is_none() {
                        filled = fill_step(owner, storage, &mut filling, 9);
                    }
                    if planted.is_some()
                        && refused.is_none()
                        && let Some(refusal) = duties.step_refusal
                    {
                        refused = Some(refusal);
                        held = Some((
                            duties.read.is_some(),
                            duties.unsettled.is_some(),
                            duties.open,
                        ));
                    }
                    // The case owes a publication until its second Publish is submitted, so the tenure runs two
                    // passes, the second over the first one's membership.
                    let idle = matches!(duties.capture.as_ref().unwrap().pass, Pass::Idle);
                    if second.is_none() && idle {
                        duties.owe_publication();
                    }
                    // The second Publish is parked at the store: its request stays unanswered and uncommitted.
                    let submitted = (duties.lane.inline_mut().deferred().next())
                        .map(|publish| publish.staged.named());
                    if let Some(named) = submitted {
                        match first {
                            None => first = Some(named),
                            Some(_) if second.is_none() => {
                                second = Some(named);
                                armed.set(true);
                                duties.capture.as_mut().unwrap().publish_due = false;
                            }
                            Some(_) => behind = Some(named),
                        }
                    }
                    // A submitted step whose log holds a durable end above its certified one certifies first; the
                    // record moves under it, to the parked Publish's exact name, so its write loses its version.
                    let certifies = storage
                        .with_suffix(|log| log.durable() > log.recorded().certified)
                        .unwrap_or(false);
                    let due = filled.is_some() && duties.stepping && certifies;
                    if due && planted.is_none() && behind.is_none() {
                        let fenced = second.expect("premise: the second Publish ran");
                        replaced_record(&store, |record| record.checkpoint = Some(fenced));
                        planted = Some((now, commits()));
                    }
                    while duties.lane.inline_mut().release_deferred() {}
                    let viewed = planted.is_some_and(|(at, _)| now >= at + 6 * VIEW_US);
                    // The bound ends a run whose premise failed, and the assertions below name that premise.
                    ended.set(viewed || behind.is_some() || now >= 200 * VIEW_US);
                    exit
                },
            )
        });
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(cold, Some(true), "premise: the tenure attached cold");
        let (own, fenced) = (first.unwrap(), second.expect("premise: a second Publish"));
        assert!(
            fenced.capture > own.capture && fenced.slot != own.slot,
            "premise: the second Publish is a higher capture in another slot"
        );
        assert_eq!(
            settled,
            Some(((vec![own, fenced], false), vec![fenced.slot], Some(own))),
            "premise: the settling Confirm of the first checkpoint won, the set quarantined the parked Publish's \
             slot, and the duties still keep its name"
        );
        assert_eq!(
            filled,
            Some(Ok(())),
            "premise: a FILL entered the tenure's suffix"
        );
        assert_eq!(
            behind, None,
            "premise: no Publish followed the parked one, so the record still named the first checkpoint"
        );
        let (_, planted) = planted.expect("premise: a step's certification was due");
        assert_eq!(
            (refused, held),
            (
                Some(WriteRefused::Store(StoreError::Refused(Refusal::Condition))),
                Some((false, false, Open::Opened))
            ),
            "premise: the step lost its version, with no read held and no Publish unsettled"
        );
        assert_eq!(
            (duties.open, commits()),
            (Open::Stopped, planted),
            "the View that names the Publish the settling Confirm fenced out stops the open, and no certification \
             commits over it"
        );
    });
}

/// VerifiedBeforePublish control, planted: the Publish carries the owner thread's epoch minus one, as an epoch read
/// before a load commit would. It is refused `Replaced` before any request, and the stage's slot is quarantined.
#[test]
fn a_publish_under_a_stale_epoch_is_refused_replaced() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = capture_duties(&stage);
        let before = shard_record(&stage.store);
        let store = stage.store.clone();
        let mut commits = None;
        let mut slot = None;
        let ended = Cell::new(false);
        STALE_EPOCH.with(|stale| stale.set(true));
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                slot = slot.or(pass_slot(&duties));
                let capture = duties.capture.as_ref().unwrap();
                if matches!(capture.pass, Pass::Proving { .. }) {
                    commits = Some(store.0.borrow().commit_count(&Key::Shard(shard())));
                }
                ended.set(capture.abandoned == 1 && matches!(capture.pass, Pass::Idle));
                exit
            },
        );
        STALE_EPOCH.with(|stale| stale.set(false));
        assert_eq!(served.exit, Exit::Stopped);
        let capture = duties.capture.as_ref().unwrap();
        assert_eq!(capture.refusal, Some(WriteRefused::Replaced));
        let after = stage.store.0.borrow().commit_count(&Key::Shard(shard()));
        assert_eq!(
            commits,
            Some(after),
            "the refused Publish made no shard-record write"
        );
        assert_eq!(capture.published, 0);
        assert_eq!(shard_record(&stage.store).checkpoint, before.checkpoint);
        assert!(duties.here().quarantined().contains(&slot.unwrap()));
        let (unresolved, slots) = duties.here().unresolved();
        assert_eq!(
            duties.quarantine(),
            Gauge::known(unresolved, slots),
            "the stage's end refreshed the gauge"
        );
        assert_eq!(unresolved, 1);
    });
}

/// Control for PossNamedCoversStore, planted: a unit write of a stage over another set, staged while the Publish
/// holds the tenure's set on the lane, fails the single-holder check.
#[test]
fn a_unit_write_while_the_publish_holds_the_set_fails_the_single_holder_check() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = capture_duties(&stage);
        duties.lane.inline_mut().hold();
        let mut failure = None;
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
                let mut other = PossiblyNamed::new((shard(), 1), layout(), None);
                let staged = StagedCheckpoint::reserved_at(
                    &mut other,
                    Checkpoint {
                        shard: shard(),
                        session: 1,
                        capture: 1,
                    },
                    1,
                    vec![Box::new([0; UNIT_LEN])],
                );
                let planted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    duties.unit(owner, (1, staged), (Unit::Write(0), 0), now + VIEW_US);
                }));
                failure = planted
                    .err()
                    .and_then(|panic| panic.downcast::<&str>().ok());
                Some(Exit::Stopped)
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let failure = failure.expect("the planted unit write fails");
        assert!(failure.starts_with("PossNamedCoversStore"), "{failure}");
    });
}

/// STORE-OFF-POLL: while the helpers hold the encode's terminal for longer than eight view periods, the view keeps
/// running on the lane and every GET completes; the pass resumes once the terminal lands.
#[test]
fn a_held_encode_terminal_leaves_views_running_and_gets_served() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = capture_duties(&stage);
        let views = Cell::new(0);
        let gets = Cell::new(0);
        let gets_held = Cell::new(None::<u64>);
        let held = Cell::new(None::<u64>);
        let done = Cell::new(false);
        let mut pending: Option<(RequestId, Vec<u8>)> = None;
        PARK_RECOVERY.with(|park| park.set(true));
        let (served, _) = stage.serve_until(
            |rounds, _, stop| {
                let active = rounds.client.borrow().state() == SessionState::Active;
                if held.get().is_some() && active && pending.is_none() {
                    pending = Some((rounds.get(1 + (gets.get() % 4) as u8), Vec::new()));
                }
                if let Some((id, bytes)) = pending.as_mut()
                    && let Some(outcome) = rounds.fetched(*id, bytes)
                {
                    assert_eq!(outcome, Fetched::Complete);
                    gets.set(gets.get() + 1);
                    pending = None;
                }
                if done.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let viewed = duties.view_at;
                let exit = duties.turn(owner, now);
                let encoding =
                    matches!(duties.capture.as_ref().unwrap().pass, Pass::Encoding { .. });
                match held.get() {
                    None if encoding => held.set(Some(now)),
                    Some(from) if encoding => {
                        views.set(views.get() + u64::from(duties.view_at != viewed));
                        if now >= from + 8 * VIEW_US {
                            gets_held.set(gets_held.get().or(Some(gets.get())));
                            owner.release_parked();
                        }
                    }
                    _ => {}
                }
                done.set(published(&duties) == 1);
                exit
            },
        );
        PARK_RECOVERY.with(|park| park.set(false));
        assert_eq!(served.exit, Exit::Stopped);
        assert!(
            views.get() >= 7,
            "views ran while the encode was held: {}",
            views.get()
        );
        let gets_held = gets_held.get().expect("the hold ended by its release");
        assert!(
            gets_held >= 4,
            "GETs completed while the encode was held: {gets_held}"
        );
    });
}

/// Stage and quarantine state at the end of the abandoned first pass. `commanded` records whether the stage issued
/// a unit command after the removal.
struct Released {
    slot: u32,
    commanded: bool,
    quarantined: Vec<u32>,
    gauge: Gauge,
}

/// Removing a snapshot member while the suffix is closed ends the fresh tenure's first pass. The member's FILL lands
/// ahead of the open's settle, where that pass starts, so the pass's snapshot holds it. If `after_write` is
/// true, removal follows the first staged unit write; otherwise, removal occurs on the walk's first turn.
fn removal_with_the_suffix_closed(after_write: bool) -> Released {
    staged_fresh(fresh_store(), |mut stage| {
        let mut duties = capture_duties_under(&stage, policy_every(5_000_000));
        let storage = stage.storage;
        let mut filling: Filling<'_> = None;
        let (mut filled, mut removed, mut abandoned) = (None, None, None);
        let mut slot = None;
        let mut commanded = false;
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                if filled.is_none() {
                    let idle = matches!(duties.capture.as_ref().unwrap().pass, Pass::Idle);
                    assert!(idle, "the FILL lands ahead of the first pass");
                    filled = fill_step(owner, storage, &mut filling, 9);
                }
                let capture = duties.capture.as_ref().unwrap();
                let unit = match &capture.pass {
                    Pass::Writing { unit, .. } => Some(*unit),
                    _ => None,
                };
                commanded |= removed.is_some()
                    && capture.abandoned == 0
                    && unit.is_some_and(|unit| unit != Unit::Write(0));
                let at = match after_write {
                    true => unit == Some(Unit::Written(0)),
                    false => {
                        matches!(&capture.pass, Pass::Walking { cut, .. } if cut.is_empty())
                    }
                };
                if at && filled == Some(Ok(())) && removed.is_none() {
                    assert_eq!(capture.published, 0, "the removal falls in the first pass");
                    assert!(
                        !log_open(storage),
                        "a record naming no checkpoint leaves the log closed"
                    );
                    let mut budget = WorkBudget::new(1 << 20);
                    removed = Some(owner.invalidate(&object_key(9), 4, &mut budget).is_ok());
                }
                if removed.is_some() && slot.is_none() {
                    slot = pass_slot(&duties);
                }
                if capture.abandoned == 1 && abandoned.is_none() {
                    assert_eq!(
                        capture.refusal, None,
                        "the proof refused, before any Publish"
                    );
                    abandoned = Some((duties.here().quarantined().to_vec(), duties.quarantine()));
                }
                ended.set(
                    duties.open == Open::Opened && published(&duties) == 1 && log_open(storage),
                );
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!((filled, removed), (Some(Ok(())), Some(true)));
        let (quarantined, gauge) = abandoned.expect("the first pass was abandoned");
        let named = shard_record(&stage.store).checkpoint.unwrap();
        assert!(!quarantined.contains(&named.slot));
        Released {
            slot: slot.expect("the first pass staged"),
            commanded,
            quarantined,
            gauge,
        }
    })
}

/// With the suffix closed, removing a snapshot member during the walk releases the pass. The capture refuses a
/// released pass's unit submit, so the pass ends with its stage unexposed: the stage's slot is free again and the
/// quarantine stays empty.
#[test]
fn a_removal_during_the_walk_with_the_suffix_closed_ends_the_pass_before_a_unit_write() {
    let released = removal_with_the_suffix_closed(false);
    assert!(!released.commanded, "no unit command followed the removal");
    assert_eq!(released.quarantined, [0u32; 0], "no slot was spent");
    assert_eq!(
        released.gauge,
        Gauge::known(0, 3),
        "the abandon refreshed the gauge"
    );
}

/// QuarantineUntilBarrier: with the suffix closed, removing a snapshot member once the stage's first unit write is
/// staged ends the pass with that slot exposed, so the abandoned stage's slot is quarantined.
#[test]
fn a_removal_after_a_unit_write_with_the_suffix_closed_quarantines_the_slot() {
    let released = removal_with_the_suffix_closed(true);
    assert_eq!(
        released.quarantined,
        [released.slot],
        "the abandoned stage's slot is quarantined"
    );
    assert_eq!(
        released.gauge,
        Gauge::known(1, 3),
        "the abandon refreshed the gauge"
    );
}

/// A first Publish in a fresh tenure whose write commits but whose reply is lost: the open runs again from the next
/// view, its Confirm settles the set and the suffix opens over the published checkpoint, so a later FILL publishes.
#[test]
fn a_first_publish_that_commits_with_a_lost_reply_still_opens_the_suffix() {
    staged_fresh(fresh_store(), |mut stage| {
        let unanswered = Unanswered::over(&stage.store, Arm::Timeout { commit: true });
        let armed = Rc::clone(&unanswered.armed);
        let client = Client::open(unanswered, MemLog::default()).unwrap();
        let mut duties = Duties::new(
            (
                &HostGate::qualified(),
                crate::failover::reconcile::StandbyGate::qualified(),
            ),
            Lane::inline(client, stage.storage),
            records(),
            None,
            bounds(),
            periods(),
        )
        .capturing(policy(), EngineBudget::unlimited())
        .unwrap();
        let (storage, store) = (stage.storage, stage.store.clone());
        let mut filling: Filling<'_> = None;
        let (mut proved, mut refusal, mut filled) = (None, None, None);
        let mut opened_after = None;
        let (mut early, mut confirmed) = (None, None);
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                early.get_or_insert(owner.lends_ahead());
                let exit = duties.turn(owner, now);
                let waits = matches!(duties.open, Open::Due | Open::Viewing | Open::Confirming);
                if !waits && confirmed.is_none() {
                    confirmed = Some((
                        duties
                            .capture
                            .as_ref()
                            .map_or(0, |capture| capture.published),
                        owner.lends_ahead(),
                    ));
                }
                let capture = duties.capture.as_ref().unwrap();
                if let Pass::Proving { staged, .. } = &capture.pass
                    && proved.is_none()
                {
                    proved = Some(staged.named());
                    armed.set(true);
                }
                refusal = refusal.or(capture.refusal);
                if refusal.is_some() && log_open(storage) && opened_after.is_none() {
                    opened_after = Some((capture.published, shard_record(&store).checkpoint));
                }
                if refusal.is_some() && log_open(storage) && filled.is_none() {
                    filled = fill_step(owner, storage, &mut filling, 9);
                }
                ended.set(filled.is_some());
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(
            (early, confirmed),
            (Some(false), Some((0, true))),
            "a fresh shard's record names nothing of another tenure: the volume lends ahead from the turn its open's Confirm settles, ahead of any Publish"
        );
        assert!(
            matches!(
                refusal,
                Some(WriteRefused::Store(
                    crate::storage::store::StoreError::Unknown
                ))
            ),
            "{refusal:?}"
        );
        assert_eq!(
            opened_after,
            Some((1, proved)),
            "the suffix opened over the lost reply's checkpoint, which the Confirm counted as published"
        );
        assert_eq!(
            filled,
            Some(Ok(())),
            "a FILL publishes once the suffix opened"
        );
    });
}

/// What placed the start of the capture pass in flight, read on the turn the pass left `Idle`. A pass that serves a
/// due publication was placed by it: by a suffix step's signal where a step sampled one, and by the tenure's open
/// otherwise. Any other pass was placed by the policy's time ceiling where `ceiling` holds, the policy's reading of
/// that turn's time; where it does not, the label names no cause, since the read establishes none.
fn placed_by(duties: &CaptureDuties<'_>, ceiling: bool) -> &'static str {
    let serving_due = duties.capture.as_ref().unwrap().serving_due;
    let sampled = duties.suffix_due().is_some_and(|due| due.publication);
    match (serving_due, sampled, ceiling) {
        (true, true, _) => "a suffix step's signal",
        (true, false, _) => "the open",
        (false, _, true) => "the time ceiling",
        (false, _, false) => "neither a due publication nor the time ceiling",
    }
}

/// A cold tenure, whose opened record names no checkpoint, owes its first publication from its open and from no
/// turn ahead of it: its first capture pass starts on the turn the open settles, and the owner's entry reads the
/// publication owed on each turn from that one until the first Publish settles. The tenure FILLs from that turn
/// on. Its first FILL commits unrecorded and releases the pass. The retry starts no earlier than one view period
/// behind the released pass's end, ahead of the policy's time ceiling of two view periods, and holds the log
/// required and closed over what the tenure stored by then. The
/// log refuses each FILL `History` from the retry's start until the open that runs again behind the retry's
/// Publish opens it: nine FILLs, the first 3,300 and the last 4,900 microseconds behind the open. The policy's
/// time ceiling places no pass of this history. The serving runs its encodes on the test's own thread.
#[test]
fn a_cold_tenure_under_fills_starts_its_first_pass_when_its_open_settles() {
    use super::step_tests::{fill, idle, tick_fills};
    staged_fresh(fresh_store(), |mut stage| {
        let mut duties = capture_duties_under(&stage, policy_every(5_000_000));
        let storage = stage.storage;
        let mut filling: Filling<'_> = None;
        let mut n = 9;
        let (mut opened_at, mut early, mut owed) = (None, false, true);
        // Each pass's start with what placed it, each pass's end and each refused FILL, in microseconds behind
        // the open.
        let (mut starts, mut ends, mut refused) = (Vec::new(), Vec::new(), Vec::new());
        let recorded = Cell::new(false);
        let (served, _) = crate::host::serve::tests::inline(|| {
            stage.serve_until(
                |_, _, stop| {
                    if recorded.get() {
                        stop.store(true, Ordering::Release);
                    }
                },
                |owner, now| {
                    let (ceiling, was_idle) =
                        (duties.capture_due(now) == Some(true), idle(&duties));
                    let exit = duties.turn(owner, now);
                    if opened_at.is_none() && duties.open != Open::Opened {
                        early |= duties.capture.as_ref().unwrap().publish_due;
                        return exit;
                    }
                    let behind = now - *opened_at.get_or_insert(now);
                    if published(&duties) == 0 {
                        let entry = owner.report_entry(now, &duties.observed());
                        owed &= entry.and_then(|entry| entry.publication_due) == Some(true);
                    }
                    match (was_idle, idle(&duties)) {
                        (true, false) => starts.push((placed_by(&duties, ceiling), behind)),
                        (false, true) => ends.push(behind),
                        _ => {}
                    }
                    tick_fills(storage, now);
                    match fill(owner, storage, &mut filling, (n, &content(n, n))) {
                        Some(Err(FillPublishError::History)) => refused.push(behind),
                        Some(Ok(())) => recorded.set(log_open(storage)),
                        Some(Err(other)) => panic!("the FILL of object {n}: {other:?}"),
                        None => return exit,
                    }
                    n += 1;
                    exit
                },
            )
        });
        assert_eq!(served.exit, Exit::Stopped);
        let encoded_on = duties.capture.as_ref().unwrap().encoded_on.clone();
        let here = std::thread::current().name().map(str::to_owned);
        assert_eq!(encoded_on, here, "the encode runs on the test thread");
        assert!(!early, "no publication is due ahead of the open's settle");
        assert!(
            owed,
            "the entry reads the publication owed from the open's settle until the first Publish settles"
        );
        let span = refused.first().zip(refused.last());
        let (placed, behind) = starts[0];
        assert_eq!(
            (placed, behind),
            ("the open", 0),
            "the first pass starts when the open settles: {placed} placed it {behind} microseconds behind the \
             open, and the log refused {} FILLs `History`, the first and the last {span:?} microseconds behind it",
            refused.len()
        );
        let (ended, retried) = (ends[0], starts[1].1);
        assert!(
            retried >= ended + VIEW_US && retried < 2 * VIEW_US && refused[0] >= retried,
            "under a ceiling of two view periods the retry starts one view period or more behind the released \
             pass's end and ahead of the ceiling, and each refusal follows that start: the pass ended at {ended}, \
             the retry started at {retried}, refusals at {refused:?}"
        );
        assert_eq!(
            (refused.len(), span),
            (9, Some((&3_300, &4_900))),
            "the FILLs refused `History` behind the retry's start, the first and the last in microseconds behind \
             the open"
        );
        assert!(
            starts
                .iter()
                .all(|&(placed, _)| placed != "the time ceiling"),
            "the time ceiling places no pass of this history: {starts:?}"
        );
    });
}

/// A cold open under a time ceiling that is already due as the open settles, and shorter than one view period,
/// sets the first publication due all the same: the pass that starts on that turn serves it, where the ceiling
/// alone would start a pass that serves none, and the owner's entry reads the publication owed on each turn until
/// the first Publish settles. The tenure FILLs from the open on. Its first FILL releases the pass, which ends
/// unpublished ahead of the next ceiling, and the retry serves the owed publication as well and starts when the
/// ceiling is next due, one ceiling behind the first start: where the ceiling alone would place it, and ahead of
/// one view period behind the released pass's end.
#[test]
fn a_cold_open_under_a_time_ceiling_already_due_serves_the_owed_publication_and_retries_at_the_ceiling()
 {
    use super::step_tests::{fill, idle, tick_fills};
    const CEILING_US: u64 = 1_000;
    staged_fresh(fresh_store(), |mut stage| {
        let mut duties = capture_duties_under(&stage, policy_every(CEILING_US * 1_000));
        let storage = stage.storage;
        let mut filling: Filling<'_> = None;
        let mut n = 9;
        let (mut opened_at, mut premise, mut owed) = (None, false, true);
        // Each pass's start with what placed it, and each pass's end with the Publishes settled by then, at their
        // turns' times.
        let (mut starts, mut ends) = (Vec::new(), Vec::new());
        let recorded = Cell::new(false);
        let (served, _) = crate::host::serve::tests::inline(|| {
            stage.serve_until(
                |_, _, stop| {
                    if recorded.get() {
                        stop.store(true, Ordering::Release);
                    }
                },
                |owner, now| {
                    let (ceiling, was_idle) =
                        (duties.capture_due(now) == Some(true), idle(&duties));
                    let exit = duties.turn(owner, now);
                    if opened_at.is_none() {
                        if duties.open != Open::Opened {
                            return exit;
                        }
                        (opened_at, premise) = (Some(now), ceiling);
                    }
                    if published(&duties) == 0 {
                        let entry = owner.report_entry(now, &duties.observed());
                        owed &= entry.and_then(|entry| entry.publication_due) == Some(true);
                    }
                    match (was_idle, idle(&duties)) {
                        (true, false) => starts.push((placed_by(&duties, ceiling), now)),
                        (false, true) => ends.push((now, published(&duties))),
                        _ => {}
                    }
                    tick_fills(storage, now);
                    match fill(owner, storage, &mut filling, (n, &content(n, n))) {
                        Some(Ok(())) => recorded.set(log_open(storage)),
                        Some(Err(FillPublishError::History)) => {}
                        Some(Err(other)) => panic!("the FILL of object {n}: {other:?}"),
                        None => return exit,
                    }
                    n += 1;
                    exit
                },
            )
        });
        assert_eq!(served.exit, Exit::Stopped);
        let opened_at = opened_at.expect("the open settles");
        assert!(
            premise,
            "premise: the time ceiling is due ahead of the turn the open settles"
        );
        assert_eq!(
            starts[0],
            ("the open", opened_at),
            "the first pass starts on the open's turn and serves the owed publication: {starts:?}"
        );
        assert!(
            owed,
            "the entry reads the publication owed from the open's settle until the first Publish settles"
        );
        let ((ended, published), (placed, retried)) = (ends[0], starts[1]);
        assert_eq!(
            (published, placed),
            (0, "the open"),
            "the first pass ends unpublished, and its retry serves the owed publication: {starts:?}"
        );
        assert!(
            ended < opened_at + CEILING_US && CEILING_US < VIEW_US,
            "premise: the released pass ends ahead of the next ceiling, which is shorter than one view period: \
             the pass ended at {ended} behind an open at {opened_at}"
        );
        assert_eq!(
            retried,
            opened_at + CEILING_US,
            "the retry starts when the time ceiling is next due, one ceiling behind the first start, and waits \
             no view period behind the released pass's end at {ended}"
        );
    });
}

/// What a cold tenure read whose first Publish timed out at the store.
struct TimedOut {
    /// The turn the open settled, and whether the policy's time ceiling was due ahead of it.
    opened: (u64, bool),
    /// Each pass's start, with whether it serves a due publication.
    starts: Vec<(bool, u64)>,
    /// Each pass's end, with the Publishes settled and the last Publish's refusal by then.
    ends: Vec<(u64, u64, Option<WriteRefused>)>,
    /// The slots quarantined, and the slots quarantined or held for an unsettled write, as the first pass ended.
    slots: (usize, u64),
    /// The turn the open stood opened again behind the store error.
    reopened: u64,
    /// The turn the open's Confirm settled a Publish that committed with its reply lost.
    settled: Option<u64>,
    /// Whether the record names a checkpoint at the end.
    named: bool,
}

/// Serves a cold tenure under a time ceiling of `ceiling_us` whose store takes a timeout at the first pass's
/// Publish, until a second pass ends. Where `commit` is false nothing commits, and the second pass is the retry.
/// Where it is true the write commits with its reply lost, and the open that runs again settles it; on that
/// turn the case marks a publication due, as a suffix step's signal does, and the second pass serves it.
fn a_cold_first_publish_times_out(ceiling_us: u64, commit: bool) -> TimedOut {
    staged_fresh(fresh_store(), |mut stage| {
        let unanswered = Unanswered::over(&stage.store, Arm::Timeout { commit });
        let armed = Rc::clone(&unanswered.armed);
        let client = Client::open(unanswered, MemLog::default()).unwrap();
        let mut duties = Duties::new(
            (
                &HostGate::qualified(),
                crate::failover::reconcile::StandbyGate::qualified(),
            ),
            Lane::inline(client, stage.storage),
            records(),
            None,
            bounds(),
            periods(),
        )
        .capturing(policy_every(ceiling_us * 1_000), EngineBudget::unlimited())
        .unwrap();
        let store = stage.store.clone();
        let (mut opened_at, mut left, mut reopened) = (None, false, None);
        let (mut starts, mut ends, mut slots) = (Vec::new(), Vec::new(), None);
        let mut settled = None;
        let done = Cell::new(false);
        let (served, _) = crate::host::serve::tests::inline(|| {
            stage.serve_until(
                |_, _, stop| {
                    if done.get() {
                        stop.store(true, Ordering::Release);
                    }
                },
                |owner, now| {
                    let ceiling = duties.capture_due(now) == Some(true);
                    let was_idle = matches!(duties.capture.as_ref().unwrap().pass, Pass::Idle);
                    let exit = duties.turn(owner, now);
                    let opened = duties.open == Open::Opened;
                    if opened_at.is_none() {
                        if !opened {
                            return exit;
                        }
                        opened_at = Some((now, ceiling));
                    }
                    left |= !opened;
                    if left && opened && reopened.is_none() {
                        reopened = Some(now);
                    }
                    let capture = duties.capture.as_ref().unwrap();
                    // The store takes the timeout at the first pass's Publish, the next write of the shard record.
                    if starts.len() == 1 && matches!(capture.pass, Pass::Proving { .. }) {
                        armed.set(true);
                    }
                    match (was_idle, matches!(capture.pass, Pass::Idle)) {
                        (true, false) => starts.push((capture.serving_due, now)),
                        (false, true) => {
                            ends.push((now, capture.published, capture.refusal));
                            if let (None, super::Set::Here(possible)) = (slots, &duties.possible) {
                                slots =
                                    Some((possible.quarantined().len(), possible.unresolved().0));
                            }
                        }
                        _ => {}
                    }
                    let confirmed = commit && capture.published == 1 && ends.len() == 1;
                    if confirmed && settled.is_none() {
                        settled = Some(now);
                        duties.capture.as_mut().unwrap().publish_due = true;
                    }
                    done.set(ends.len() == 2);
                    exit
                },
            )
        });
        assert_eq!(served.exit, Exit::Stopped);
        TimedOut {
            opened: opened_at.expect("the open settles"),
            starts,
            ends,
            slots: slots.expect("the set is on the owner thread as the first pass ends"),
            reopened: reopened.expect("the open runs again from the view and stands opened"),
            settled,
            named: shard_record(&store).checkpoint.is_some(),
        }
    })
}

/// A cold tenure's first Publish that ends in a store error with nothing committed keeps the cold open's cause
/// for its retry. Under a time ceiling already due as the open settles, and shorter than one view period, the
/// first pass serves the owed publication and its Publish times out at the store. The duties then hold no read,
/// and the open runs again from the next view. The retry serves the owed publication as well and starts on the
/// turn that open stands opened again, where the ceiling alone would place it and inside one view period of the
/// first pass's end; its Publish commits, and the record names the tenure's first checkpoint.
#[test]
fn a_cold_first_publish_that_times_out_uncommitted_retries_when_its_open_stands_opened_again() {
    const CEILING_US: u64 = 1_000;
    let read = a_cold_first_publish_times_out(CEILING_US, false);
    let (opened_at, ceiling_due) = read.opened;
    assert!(
        ceiling_due && CEILING_US < VIEW_US,
        "premise: the time ceiling, shorter than one view period, is due ahead of the turn the open settles"
    );
    assert_eq!(
        read.starts[0],
        (true, opened_at),
        "the first pass starts on the open's turn and serves the owed publication: {:?}",
        read.starts
    );
    let (ended, published, refusal) = read.ends[0];
    assert!(
        published == 0 && matches!(refusal, Some(WriteRefused::Store(_))),
        "premise: the first pass's Publish ends in a store error: {:?}",
        read.ends
    );
    assert!(
        ended < read.reopened && read.reopened < ended + VIEW_US,
        "premise: the open stands opened again inside one view period of the first pass's end at {ended}: {}",
        read.reopened
    );
    assert_eq!(
        read.starts[1],
        (true, read.reopened),
        "the retry serves the owed publication and starts on the turn the open stands opened again, and waits \
         no view period behind the first pass's end at {ended}: {:?}",
        read.starts
    );
    assert_eq!(
        read.ends[1].1, 1,
        "the retry's Publish commits: {:?}",
        read.ends
    );
    assert!(read.named, "the record names the tenure's first checkpoint");
}

/// A Publish that was sent spends its stage's slot as a failed stage does, so the retry behind a cold tenure's
/// first Publish that ends in a store error waits for the time ceiling. The stage's slot is not quarantined: the
/// set holds it for the unsettled write, and no reservation may take it. Under a time ceiling of 24 view periods
/// the open stands opened again, and one view period passes behind the first pass's end, far ahead of the
/// ceiling; the retry serves the owed publication and starts when the ceiling is next due, one ceiling behind
/// the first start. Its Publish commits, and the record names the tenure's first checkpoint.
#[test]
fn a_cold_first_publish_that_times_out_uncommitted_holds_its_retry_to_a_long_time_ceiling() {
    const CEILING_US: u64 = 24 * VIEW_US;
    let read = a_cold_first_publish_times_out(CEILING_US, false);
    let (opened_at, ceiling_due) = read.opened;
    assert!(
        !ceiling_due,
        "premise: the time ceiling is not due as the open settles"
    );
    assert_eq!(
        read.starts[0],
        (true, opened_at),
        "the first pass starts on the open's turn and serves the owed publication: {:?}",
        read.starts
    );
    let (ended, published, refusal) = read.ends[0];
    assert!(
        published == 0 && matches!(refusal, Some(WriteRefused::Store(_))),
        "premise: the first pass's Publish ends in a store error: {:?}",
        read.ends
    );
    assert_eq!(
        read.slots,
        (0, 1),
        "premise: the stage's slot is held for the unsettled write and is not quarantined"
    );
    assert!(
        read.reopened.max(ended) + VIEW_US < opened_at + CEILING_US,
        "premise: the open stands opened again, and one view period ends behind the first pass's end at \
         {ended}, ahead of the ceiling: {}",
        read.reopened
    );
    assert_eq!(
        read.starts[1],
        (true, opened_at + CEILING_US),
        "the retry serves the owed publication and starts when the time ceiling is next due, one ceiling \
         behind the first start: {:?}",
        read.starts
    );
    assert_eq!(
        read.ends[1].1, 1,
        "the retry's Publish commits: {:?}",
        read.ends
    );
    assert!(read.named, "the record names the tenure's first checkpoint");
}

/// A first Publish that commits with its reply lost is settled by the Confirm of the open that runs again, and
/// that settle ends the wait for the time ceiling which the first pass's end set while the publication stood
/// due. Under a time ceiling of 24 view periods a publication that comes due on the settle's turn starts its
/// pass inside one view period of it, far ahead of the ceiling, and that pass publishes.
#[test]
fn the_settle_of_a_cold_first_publish_with_a_lost_reply_ends_the_wait_for_the_time_ceiling() {
    const CEILING_US: u64 = 24 * VIEW_US;
    let read = a_cold_first_publish_times_out(CEILING_US, true);
    let (opened_at, _) = read.opened;
    let (_, published, refusal) = read.ends[0];
    assert!(
        published == 0 && matches!(refusal, Some(WriteRefused::Store(_))),
        "premise: the first pass's Publish ends in a store error: {:?}",
        read.ends
    );
    let settled = read
        .settled
        .expect("the open's Confirm settles the committed Publish");
    assert!(
        settled + VIEW_US < opened_at + CEILING_US,
        "premise: one view period behind the settle at {settled} lies ahead of the ceiling"
    );
    let (serving, started) = read.starts[1];
    assert!(
        serving && settled < started && started < settled + VIEW_US,
        "the pass that serves the publication due at the settle starts inside one view period of it, at \
         {settled}, and waits for no ceiling: {:?}",
        read.starts
    );
    assert_eq!(
        read.ends[1].1, 2,
        "that pass's Publish commits behind the one the Confirm settled: {:?}",
        read.ends
    );
}

/// A cold tenure whose stage's unit writes fail spends its checkpoint slots one time ceiling apart, the pace of
/// duties that set no publication due at a cold open. The tenure is idle, and its device fails every write from
/// the open's settle on, under a time ceiling of 24 view periods. The pass at the open serves the owed
/// publication, stages its unit write four times and ends abandoned with its slot quarantined. Each retry
/// serves the owed publication as well and starts when the ceiling is next due, one ceiling behind the start
/// before it and not one view period behind the pass before it; each ends as the first did. The layout holds
/// three slots, so the third pass spends the last, two ceilings behind the open, and the start the next ceiling
/// brings is refused for want of a slot.
#[test]
fn a_cold_tenure_under_failing_unit_writes_spends_its_slots_one_time_ceiling_apart() {
    use crate::storage::device::sim::{Captured, Fault};
    use crate::storage::device::{DeviceStatus, Operation};
    const CEILING_US: u64 = 24 * VIEW_US;
    staged_fresh(fresh_store(), |mut stage| {
        let mut duties = capture_duties_under(&stage, policy_every(CEILING_US * 1_000));
        let mut opened_at = None;
        // Each pass's start with whether it serves a due publication, and each pass's end with the passes
        // abandoned and the slots quarantined by then, at their turns' times.
        let (mut starts, mut ends) = (Vec::new(), Vec::new());
        let mut refused_at = None;
        let (failing, done) = (Cell::new(false), Cell::new(false));
        let (served, _) = crate::host::serve::tests::inline(|| {
            stage.serve_until(
                |rounds, _, stop| {
                    if failing.get() {
                        for event in &rounds.control.capture().events {
                            if let Captured::Submitted {
                                token,
                                operation: Operation::Write,
                                ..
                            } = *event
                            {
                                let status = Fault::Status(DeviceStatus::Kernel(-5));
                                let _ = rounds.control.try_fault(token, status);
                            }
                        }
                    }
                    rounds.control.clear_capture();
                    if done.get() {
                        stop.store(true, Ordering::Release);
                    }
                },
                |owner, now| {
                    let was_idle = matches!(duties.capture.as_ref().unwrap().pass, Pass::Idle);
                    let exit = duties.turn(owner, now);
                    if opened_at.is_none() {
                        if duties.open != Open::Opened {
                            return exit;
                        }
                        opened_at = Some(now);
                        failing.set(true);
                    }
                    let quarantined = duties.here().quarantined().len();
                    let capture = duties.capture.as_ref().unwrap();
                    match (was_idle, matches!(capture.pass, Pass::Idle)) {
                        (true, false) => starts.push((capture.serving_due, now)),
                        (false, true) => ends.push((now, capture.abandoned, quarantined)),
                        _ => {}
                    }
                    if capture.refused > 0 && refused_at.is_none() {
                        refused_at = Some((now, duties.roll_due));
                    }
                    done.set(refused_at.is_some() || published(&duties) > 0);
                    exit
                },
            )
        });
        assert_eq!(served.exit, Exit::Stopped);
        let opened_at = opened_at.expect("the open settles");
        assert_eq!(
            starts,
            [
                (true, opened_at),
                (true, opened_at + CEILING_US),
                (true, opened_at + 2 * CEILING_US)
            ],
            "each pass serves the owed publication and starts one time ceiling behind the start before it"
        );
        let passes: Vec<(u64, usize)> = (ends.iter())
            .map(|&(_, abandoned, quarantined)| (abandoned, quarantined))
            .collect();
        assert_eq!(
            passes,
            [(1, 1), (2, 2), (3, 3)],
            "each pass ends abandoned with its stage's slot quarantined: {ends:?}"
        );
        assert!(
            ends[0].0 + VIEW_US < starts[1].1,
            "premise: one view period behind the first pass's end at {} lies ahead of the ceiling: {starts:?}",
            ends[0].0
        );
        assert_eq!(
            refused_at,
            Some((opened_at + 3 * CEILING_US, true)),
            "the start the next ceiling brings is refused for want of a slot, and the roll is due"
        );
        assert_eq!(published(&duties), 0);
    });
}

/// The time ceiling of the cases of a retry inside a hold: shorter than one view period.
const HELD_CEILING_US: u64 = 1_000;

/// What a cold tenure read whose first pass ended ahead of a unit write and whose retry the time ceiling admitted
/// inside the hold behind that pass.
struct RetriedInsideHold {
    /// The turn the open settled, and whether the policy's time ceiling was due ahead of it.
    opened: (u64, bool),
    /// Each pass's start, with whether it serves a due publication.
    starts: Vec<(bool, u64)>,
    /// Each pass's end, with the Publishes settled and, where the set is on the owner thread, the slots
    /// quarantined by then.
    ends: Vec<(u64, u64, Option<usize>)>,
}

/// Serves an idle cold tenure under a time ceiling of [`HELD_CEILING_US`] until its third pass starts. The first
/// pass runs under a budget that admits no copy and ends ahead of a unit write. Where `fails` holds, the device
/// fails each write of the second pass. Where it does not, the second pass publishes, and on the turn it ends
/// the case marks a publication due, as a suffix step's signal does.
fn a_retry_inside_the_hold_behind_an_unspent_pass(fails: bool) -> RetriedInsideHold {
    use super::step_tests::idle;
    use crate::storage::device::sim::{Captured, Fault};
    use crate::storage::device::{DeviceStatus, Operation};
    staged_fresh(fresh_store(), |mut stage| {
        let mut duties = capture_duties_under(&stage, policy_every(HELD_CEILING_US * 1_000));
        let (mut opened, mut kept) = (None, None);
        let (mut starts, mut ends) = (Vec::new(), Vec::new());
        let (failing, done) = (Cell::new(false), Cell::new(false));
        let (served, _) = crate::host::serve::tests::inline(|| {
            stage.serve_until(
                |rounds, _, stop| {
                    if failing.get() {
                        for event in &rounds.control.capture().events {
                            if let Captured::Submitted {
                                token,
                                operation: Operation::Write,
                                ..
                            } = *event
                            {
                                let status = Fault::Status(DeviceStatus::Kernel(-5));
                                let _ = rounds.control.try_fault(token, status);
                            }
                        }
                    }
                    rounds.control.clear_capture();
                    if done.get() {
                        stop.store(true, Ordering::Release);
                    }
                },
                |owner, now| {
                    let ceiling = duties.capture_due(now) == Some(true);
                    let was_idle = idle(&duties);
                    let exit = duties.turn(owner, now);
                    if opened.is_none() {
                        if duties.open != Open::Opened {
                            return exit;
                        }
                        opened = Some((now, ceiling));
                    }
                    let quarantined = match &duties.possible {
                        super::Set::Here(possible) => Some(possible.quarantined().len()),
                        _ => None,
                    };
                    let capture = duties.capture.as_mut().unwrap();
                    match (was_idle, matches!(capture.pass, Pass::Idle)) {
                        (true, false) => {
                            starts.push((capture.serving_due, now));
                            // The first pass runs under a budget that admits no copy.
                            if starts.len() == 1 {
                                let none = EngineBudget::new(0);
                                kept = Some(std::mem::replace(&mut capture.budget, none));
                            }
                        }
                        (false, true) => {
                            ends.push((now, capture.published, quarantined));
                            if let Some(budget) = kept.take() {
                                capture.budget = budget;
                            }
                            if !fails && ends.len() == 2 {
                                capture.publish_due = true;
                            }
                        }
                        _ => {}
                    }
                    failing.set(fails && starts.len() == 2 && ends.len() == 1);
                    done.set(starts.len() == 3);
                    exit
                },
            )
        });
        assert_eq!(served.exit, Exit::Stopped);
        RetriedInsideHold {
            opened: opened.expect("the open settles"),
            starts,
            ends,
        }
    })
}

/// The premises the two cases of a retry inside a hold share, and the first pass's deadline: the time ceiling,
/// shorter than one view period, is due as the open settles; the first pass starts on the open's turn and ends
/// with no slot quarantined, which holds the next start one view period behind its end; and the ceiling ends
/// that hold, so the retry starts one ceiling behind the first start, inside it.
fn deadline_behind_the_unspent_pass(read: &RetriedInsideHold) -> u64 {
    let (opened_at, ceiling_due) = read.opened;
    assert!(
        ceiling_due && HELD_CEILING_US < VIEW_US,
        "premise: the time ceiling, shorter than one view period, is due ahead of the turn the open settles"
    );
    let (first_end, published, quarantined) = read.ends[0];
    assert_eq!(
        (read.starts[0], published, quarantined),
        ((true, opened_at), 0, Some(0)),
        "the first pass starts on the open's turn and ends unpublished with no slot quarantined: {:?}",
        read.ends
    );
    let deadline = first_end + VIEW_US;
    assert!(
        read.starts[1] == (true, opened_at + HELD_CEILING_US) && read.starts[1].1 < deadline,
        "the ceiling ends the hold behind the first pass, and the retry starts inside it, ahead of {deadline}: \
         {:?}",
        read.starts
    );
    deadline
}

/// A start that the time ceiling admits inside a hold consumes that hold's deadline. A cold tenure's first pass
/// ends ahead of a unit write and holds the next start one view period; the ceiling ends that hold, and the
/// retry starts inside it. The device fails the retry's unit writes, so the retry ends with its slot
/// quarantined, ahead of the first pass's deadline, and the next pass waits for the ceiling, which is due by
/// then: it starts behind the retry's end and ahead of that deadline.
#[test]
fn a_start_the_ceiling_admits_inside_a_hold_leaves_no_deadline_behind_a_spent_retry() {
    let read = a_retry_inside_the_hold_behind_an_unspent_pass(true);
    let deadline = deadline_behind_the_unspent_pass(&read);
    let (retry_end, published, quarantined) = read.ends[1];
    assert!(
        published == 0 && quarantined == Some(1) && retry_end < deadline,
        "premise: the retry ends unpublished with its slot quarantined ahead of the first pass's deadline at \
         {deadline}: {:?}",
        read.ends
    );
    let (serving, third) = read.starts[2];
    assert!(
        serving && retry_end < third && third < deadline,
        "the next pass serves the owed publication and starts behind the retry's end at {retry_end}, where \
         the ceiling places it, ahead of the first pass's deadline at {deadline}: {:?}",
        read.starts
    );
}

/// The same start leaves no deadline behind a retry that publishes. The retry that the ceiling admitted inside
/// the first pass's hold publishes ahead of that pass's deadline, and a publication that comes due on the turn
/// it ends starts its pass behind that turn and ahead of the deadline: a hold belongs to the start it held.
#[test]
fn a_start_the_ceiling_admits_inside_a_hold_leaves_no_deadline_behind_a_published_retry() {
    let read = a_retry_inside_the_hold_behind_an_unspent_pass(false);
    let deadline = deadline_behind_the_unspent_pass(&read);
    let (retry_end, published, _) = read.ends[1];
    assert!(
        published == 1 && retry_end < deadline,
        "premise: the retry publishes ahead of the first pass's deadline at {deadline}: {:?}",
        read.ends
    );
    let (serving, third) = read.starts[2];
    assert!(
        serving && retry_end < third && third < deadline,
        "the pass that serves the publication due at the retry's end, at {retry_end}, starts ahead of the \
         first pass's deadline at {deadline}: {:?}",
        read.starts
    );
}

/// The hold behind a pass that served a refused reservation's publication outlasts a time ceiling that is
/// already due. The tenure's suffix reservation refuses `Chain`, so its open settles with the log closed and the
/// publication owed over a record that names a checkpoint. Its first pass serves that publication and ends
/// abandoned, under a budget that admits no copy, with the publication still due. The policy's ceiling, shorter
/// than one view period, comes due again inside the hold, and the retry starts one view period or more behind
/// the abandoned pass's end all the same: the ceiling ends the hold behind a cold open's publication alone.
#[test]
fn the_retry_behind_a_refused_reservation_s_pass_waits_one_view_period_under_a_ceiling_already_due()
{
    use super::status_tests::{Refused, refusing_volume};
    use super::step_tests::{idle, step_duties};
    const CEILING_US: u64 = 1_000;
    let serve = || {
        staged_over(refusing_volume(Refused::Region), |mut stage| {
            let policy = policy_every(CEILING_US * 1_000);
            let mut duties = step_duties(&stage, Some(policy));
            // Each pass's start with whether it serves a due publication, and each pass's end with the Publishes
            // settled and whether the publication is still due, at their turns' times.
            let (mut starts, mut ends) = (Vec::new(), Vec::new());
            let (mut closed, mut kept) = (false, None);
            let done = Cell::new(false);
            let (served, _) = stage.serve_until(
                |_, _, stop| {
                    if done.get() {
                        stop.store(true, Ordering::Release);
                    }
                },
                |owner, now| {
                    let was_idle = idle(&duties);
                    let exit = duties.turn(owner, now);
                    closed |= duties.open_again;
                    let capture = duties.capture.as_mut().unwrap();
                    match (was_idle, matches!(capture.pass, Pass::Idle)) {
                        (true, false) => {
                            starts.push((now, capture.serving_due));
                            if starts.len() == 1 {
                                let none = EngineBudget::new(0);
                                kept = Some(std::mem::replace(&mut capture.budget, none));
                            }
                        }
                        (false, true) => {
                            ends.push((now, capture.published, capture.publish_due));
                            if let Some(budget) = kept.take() {
                                capture.budget = budget;
                            }
                        }
                        _ => {}
                    }
                    done.set(starts.len() == 2);
                    exit
                },
            );
            assert_eq!(served.exit, Exit::Stopped);
            assert!(
                closed,
                "premise: the reservation refused and the open settled closed"
            );
            let ((first, serving), (ended, published, due)) = (starts[0], ends[0]);
            assert_eq!(
                (serving, published, due),
                (true, 0, true),
                "premise: the first pass served the owed publication and ended with it still due"
            );
            assert!(
                first + CEILING_US < ended + VIEW_US,
                "premise: the ceiling comes due again inside the hold: the pass started at {first} and ended \
                 at {ended}"
            );
            let (retried, _) = starts[1];
            assert!(
                retried >= ended + VIEW_US,
                "the retry waits one view period behind the abandoned pass's end at {ended}: it started at \
                 {retried}"
            );
        })
    };
    crate::host::serve::tests::inline(serve);
}

/// A restart over a record that names no checkpoint owes its first publication from its open as a first
/// acquisition does. Under a time ceiling no turn reaches, the first pass is in flight on the turn the open
/// settles and serves the owed publication, and the owner's entry reads the publication owed on that turn.
#[test]
fn a_restart_over_a_record_that_names_no_checkpoint_starts_its_first_pass_when_its_open_settles() {
    staged_over(super::tests::unnamed_volume(), |mut stage| {
        assert_eq!(shard_record(&stage.store).checkpoint, None, "premise");
        let mut duties = capture_duties_under(&stage, policy_every(super::step_tests::NEVER));
        let settled = Cell::new(None);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if settled.get().is_some() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                if duties.open == Open::Opened && settled.get().is_none() {
                    let capture = duties.capture.as_ref().unwrap();
                    let started = !matches!(capture.pass, Pass::Idle);
                    let entry = owner.report_entry(now, &duties.observed());
                    let owed = entry.and_then(|entry| entry.publication_due);
                    settled.set(Some((started, capture.serving_due, owed)));
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(
            settled.get(),
            Some((true, true, Some(true))),
            "on the turn the restart's open settles: whether a pass is in flight, whether it serves the owed \
             publication, and the entry's reading"
        );
    });
}

/// A warm tenure's open sets no publication due: the record its open writes names the checkpoint the tenure loaded.
/// Through two view periods behind the open, under a policy whose time ceiling no turn reaches, the capture's flag
/// stays clear and no pass starts, and the entry reads no publication owed once a step sampled the log.
#[test]
fn a_warm_tenure_s_open_sets_no_publication_due() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = capture_duties_under(&stage, policy_every(super::step_tests::NEVER));
        let (mut opened_at, mut owed) = (None, false);
        let done = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if done.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                if duties.open == Open::Opened {
                    let capture = duties.capture.as_ref().unwrap();
                    owed |= capture.publish_due || !matches!(capture.pass, Pass::Idle);
                    done.set(now >= *opened_at.get_or_insert(now) + 2 * VIEW_US);
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert!(
            !owed,
            "the open of a record that names a checkpoint owes no publication"
        );
        assert_eq!(duties.observed().publication_due, Some(false));
    });
}

/// Duties with no capture policy hold no flag, so a cold open changes nothing for them: the entry reads the owed
/// publication and the roll flag unavailable, the roll is not due, and a FILL commits unrecorded over the closed
/// log, which nothing requires.
#[test]
fn a_cold_open_with_no_capture_policy_owes_no_publication_and_sets_no_roll_due() {
    staged_fresh(fresh_store(), |mut stage| {
        let mut duties = super::step_tests::step_duties(&stage, None);
        let storage = stage.storage;
        let mut filling: Filling<'_> = None;
        let filled = Cell::new(None);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if filled.get().is_some() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                if duties.open == Open::Opened && filled.get().is_none() {
                    filled.set(fill_step(owner, storage, &mut filling, 9));
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(
            (filled.get(), log_open(storage)),
            (Some(Ok(())), false),
            "the FILL commits unrecorded"
        );
        let observed = duties.observed();
        assert_eq!((observed.publication_due, observed.roll_due), (None, None));
        assert!(!duties.roll_due());
    });
}

/// The settle that runs again behind a cold tenure's committed first Publish sets no publication due: the record it
/// writes names that Publish's checkpoint. Through two view periods behind that settle, with the policy's next time
/// ceiling behind them, the capture's flag stays clear and no second pass starts, and at their end, a suffix step
/// having sampled the opened log, the entry reads no publication owed. The serving runs its encode on the test's
/// own thread.
#[test]
fn a_settle_behind_a_committed_first_publish_sets_no_publication_due() {
    use super::step_tests::idle;
    staged_fresh(fresh_store(), |mut stage| {
        let mut duties = capture_duties_under(&stage, policy_every(10_000_000));
        let storage = stage.storage;
        let (mut reopened_at, mut starts, mut owed) = (None, 0, false);
        let done = Cell::new(false);
        let (served, _) = crate::host::serve::tests::inline(|| {
            stage.serve_until(
                |_, _, stop| {
                    if done.get() {
                        stop.store(true, Ordering::Release);
                    }
                },
                |owner, now| {
                    let was_idle = idle(&duties);
                    let exit = duties.turn(owner, now);
                    starts += u32::from(was_idle && !idle(&duties));
                    if published(&duties) >= 1 && duties.open == Open::Opened {
                        owed |= duties.capture.as_ref().unwrap().publish_due;
                        done.set(now >= *reopened_at.get_or_insert(now) + 2 * VIEW_US);
                    }
                    exit
                },
            )
        });
        assert_eq!(served.exit, Exit::Stopped);
        let encoded_on = duties.capture.as_ref().unwrap().encoded_on.clone();
        let here = std::thread::current().name().map(str::to_owned);
        assert_eq!(encoded_on, here, "the encode runs on the test thread");
        assert!(log_open(storage), "the open ran again behind the Publish");
        assert_eq!(
            (starts, owed),
            (1, false),
            "the passes started, and whether the capture held a publication due behind the second settle"
        );
        assert_eq!(duties.observed().publication_due, Some(false));
    });
}

/// A volume record whose layout maps another metadata prefix than the attached volume's stops the open before the
/// set is built: no pass starts, no unit is written and the record names no checkpoint.
#[test]
fn a_recorded_layout_over_another_prefix_stops_the_open() {
    let store = fresh_tests::store(fresh_tests::shard_record(0), fresh_tests::volume_record());
    staged_fresh(store, |mut stage| {
        let (recorded, attached) = (fresh_tests::volume_record().layout.units, layout().units);
        assert_ne!(recorded, attached);
        let mut duties = capture_duties(&stage);
        let storage = stage.storage;
        let stopped = Cell::new(None::<u64>);
        let ended = Cell::new(false);
        let mut idle = true;
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                idle &= matches!(duties.capture.as_ref().unwrap().pass, Pass::Idle);
                if duties.open == Open::Stopped && stopped.get().is_none() {
                    stopped.set(Some(now));
                }
                ended.set(stopped.get().is_some_and(|at| now >= at + 2 * VIEW_US));
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert!(idle, "no pass started");
        assert!(matches!(duties.possible, super::Set::Unbuilt));
        assert!(!log_open(storage));
        assert_eq!(shard_record(&stage.store).checkpoint, None);
    });
}

/// After a Publish whose outcome is unknown, the next view's read of the tenure names a checkpoint the tenure did not
/// write: a later pointer at a slot outside the set. The open stops on that view, so no later pass starts, no unit
/// is written to the planted slot and the record is not written again.
#[test]
fn a_view_naming_a_checkpoint_the_tenure_did_not_write_stops_the_open() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let unanswered = Unanswered::over(&stage.store, Arm::Timeout { commit: false });
        let armed = Rc::clone(&unanswered.armed);
        let client = Client::open(unanswered, MemLog::default()).unwrap();
        let mut duties = Duties::new(
            (
                &HostGate::qualified(),
                crate::failover::reconcile::StandbyGate::qualified(),
            ),
            Lane::inline(client, stage.storage),
            records(),
            None,
            bounds(),
            periods(),
        )
        .capturing(policy(), EngineBudget::unlimited())
        .unwrap();
        let inherited = shard_record(&stage.store).checkpoint.unwrap().slot;
        let store = stage.store.clone();
        let (mut first, mut planted, mut stopped) = (None, None, None);
        let mut started_after = false;
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                let capture = duties.capture.as_ref().unwrap();
                if first.is_none()
                    && let Pass::Proving { staged, .. } = &capture.pass
                {
                    first = Some(staged.slot());
                    armed.set(true);
                }
                started_after |= planted.is_some() && !matches!(capture.pass, Pass::Idle);
                if planted.is_none()
                    && let Some(refusal) = capture.refusal
                {
                    assert_eq!(
                        refusal,
                        WriteRefused::Store(crate::storage::store::StoreError::Unknown)
                    );
                    let foreign = (0..3)
                        .find(|&slot| slot != inherited && Some(slot) != first)
                        .unwrap();
                    let session = owner.tenure().get();
                    replaced_record(&store, |record| {
                        record.checkpoint = Some(NamedCheckpoint {
                            slot: foreign,
                            session,
                            capture: u32::MAX,
                            units: 1,
                        });
                    });
                    let commits = store.0.borrow().commit_count(&Key::Shard(shard()));
                    planted = Some((foreign, commits));
                }
                if duties.open == Open::Stopped && stopped.is_none() {
                    stopped = Some(now);
                }
                ended.set(stopped.is_some_and(|at| now >= at + 4 * VIEW_US));
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let (foreign, commits) = planted.expect("the first Publish's outcome was unknown");
        assert!(
            stopped.is_some(),
            "the view naming the planted pointer stopped the open"
        );
        assert!(!started_after, "no pass started after the plant");
        assert!(!duties.here().contains(foreign));
        assert_eq!(
            stage.store.0.borrow().commit_count(&Key::Shard(shard())),
            commits,
            "the tenure wrote no shard record after the plant"
        );
        assert_eq!(shard_record(&stage.store).checkpoint.unwrap().slot, foreign);
    });
}

/// In a fresh tenure whose first Publish committed with a lost reply, a view naming another pointer at the submitted
/// slot than the one the Publish submitted stops the open: no Confirm commits and the suffix stays closed.
#[test]
fn a_view_altering_an_unsettled_first_publish_stops_the_open() {
    staged_fresh(fresh_store(), |mut stage| {
        let unanswered = Unanswered::over(&stage.store, Arm::Timeout { commit: true });
        let armed = Rc::clone(&unanswered.armed);
        let client = Client::open(unanswered, MemLog::default()).unwrap();
        let mut duties = Duties::new(
            (
                &HostGate::qualified(),
                crate::failover::reconcile::StandbyGate::qualified(),
            ),
            Lane::inline(client, stage.storage),
            records(),
            None,
            bounds(),
            periods(),
        )
        .capturing(policy(), EngineBudget::unlimited())
        .unwrap();
        let (storage, store) = (stage.storage, stage.store.clone());
        let (mut submitted, mut planted, mut stopped) = (None, None, None);
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                let capture = duties.capture.as_ref().unwrap();
                if submitted.is_none()
                    && let Pass::Proving { staged, .. } = &capture.pass
                {
                    submitted = Some(staged.named());
                    armed.set(true);
                }
                if planted.is_none() && capture.refusal.is_some() {
                    let named = submitted.unwrap();
                    assert_eq!(shard_record(&store).checkpoint, Some(named));
                    replaced_record(&store, |record| {
                        record.checkpoint = Some(NamedCheckpoint {
                            capture: named.capture + 1,
                            ..named
                        });
                    });
                    planted = Some(store.0.borrow().commit_count(&Key::Shard(shard())));
                }
                if duties.open == Open::Stopped && stopped.is_none() {
                    stopped = Some(now);
                }
                ended.set(stopped.is_some_and(|at| now >= at + 2 * VIEW_US));
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let commits = planted.expect("the first Publish's reply was lost");
        assert!(stopped.is_some());
        assert_eq!(
            store.0.borrow().commit_count(&Key::Shard(shard())),
            commits,
            "no Confirm committed over the altered pointer"
        );
        assert!(!log_open(storage), "the suffix stayed closed");
    });
}

/// LOAD-BEFORE-CHAIN compares the whole name of the record's checkpoint. A cold tenure's first Publish is
/// acknowledged and the Open behind it ends on a store error, so the open returns to its View with no Publish
/// unsettled. The record that View shows names a higher capture in the slot of the tenure's own checkpoint, at a
/// higher version. The open stops there and no second Confirm follows; a guard that compared the slot alone would
/// confirm that record.
#[test]
fn a_cold_tenures_retry_view_of_a_higher_capture_in_its_own_slot_stops_the_open() {
    staged_fresh(fresh_store(), |mut stage| {
        let unanswered = Unanswered::over(&stage.store, Arm::Timeout { commit: true });
        let armed = Rc::clone(&unanswered.armed);
        let mut duties = capturing_on(&stage, unanswered, MemLog::default());
        let (storage, store) = (stage.storage, stage.store.clone());
        let commits = || store.0.borrow().commit_count(&Key::Shard(shard()));
        let (mut cold, mut timed_out, mut planted) = (None, false, None);
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                cold.get_or_insert(owner.warm_layout().is_none());
                let exit = duties.turn(owner, now);
                let capture = duties.capture.as_ref().unwrap();
                if matches!(capture.pass, Pass::Publishing { .. }) && !timed_out {
                    timed_out = true;
                    armed.set(true);
                }
                // The lane ran the Open that ended on the store's unknown reply; the duties adopt it next turn.
                let failed = Err(WriteRefused::Store(StoreError::Unknown));
                if planted.is_none() && duties.lane.inline_mut().opens().last() == Some(&failed) {
                    let own = shard_record(&store)
                        .checkpoint
                        .expect("premise: the acknowledged Publish named its checkpoint");
                    assert_eq!(duties.wrote, [own], "premise: the tenure's one Publish");
                    assert!(
                        duties.unsettled.is_none(),
                        "premise: no Publish is unsettled"
                    );
                    let higher = NamedCheckpoint {
                        capture: own.capture + 1,
                        ..own
                    };
                    replaced_record(&store, |record| record.checkpoint = Some(higher));
                    planted = Some((now, commits()));
                }
                ended.set(planted.is_some_and(|(at, _)| now >= at + 6 * VIEW_US));
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(cold, Some(true), "premise: the tenure attached cold");
        let (_, planted) = planted
            .expect("premise: the Open behind the acknowledged Publish ended on a store error");
        assert_eq!(
            (duties.open, commits()),
            (Open::Stopped, planted),
            "the View of another capture in the tenure's own slot stops the open, and no second Confirm follows"
        );
        assert!(!log_open(storage), "no log opens");
    });
}

/// LOAD-BEFORE-CHAIN: a Publish that the store refuses before any request byte is one the tenure knows it never
/// published. A cold tenure's first Publish ends that way, and the record the next View shows names that Publish's
/// checkpoint, written by another writer at a higher version. The open stops there: no Confirm writes the name
/// back, and no log opens.
#[test]
fn a_cold_tenures_view_of_the_name_of_its_unsent_first_publish_stops_the_open() {
    staged_fresh(fresh_store(), |mut stage| {
        let unsent = Unanswered::over(&stage.store, Arm::Unsent);
        let armed = Rc::clone(&unsent.armed);
        let mut duties = capturing_on(&stage, unsent, MemLog::default());
        let (storage, store) = (stage.storage, stage.store.clone());
        let commits = || store.0.borrow().commit_count(&Key::Shard(shard()));
        let (mut cold, mut submitted, mut planted) = (None, None, None);
        let mut refusal = None;
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                cold.get_or_insert(owner.warm_layout().is_none());
                let exit = duties.turn(owner, now);
                let capture = duties.capture.as_ref().unwrap();
                refusal = refusal.or(capture.refusal);
                if submitted.is_none()
                    && let Pass::Proving { staged, .. } = &capture.pass
                {
                    submitted = Some(staged.named());
                    armed.set(true);
                }
                // The lane ran the Publish and the store sent no byte of it; the duties adopt it next turn.
                let ran = matches!(capture.pass, Pass::Publishing { .. }) && !armed.get();
                if planted.is_none() && ran {
                    assert_eq!(shard_record(&store).checkpoint, None, "premise");
                    let named = submitted.expect("the Publish follows its proof");
                    rewrite::<ShardRecord>(&store, Key::Shard(shard()), |record| ShardRecord {
                        checkpoint: Some(named),
                        ..record
                    });
                    planted = Some((now, commits()));
                }
                ended.set(planted.is_some_and(|(at, _)| now >= at + 6 * VIEW_US));
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(cold, Some(true), "premise: the tenure attached cold");
        assert_eq!(
            refusal,
            Some(WriteRefused::Store(StoreError::Refused(Refusal::Unsent))),
            "premise: the store sent no byte of the first Publish"
        );
        let (_, planted) = planted.expect("premise: the first Publish ran");
        assert_eq!(
            (duties.open, commits()),
            (Open::Stopped, planted),
            "the View that names the unsent Publish's checkpoint stops the open, and no Confirm writes it back"
        );
        assert!(!log_open(storage), "no log opens");
    });
}

/// LOAD-BEFORE-CHAIN while the open stands `Opened`: a cold tenure publishes its checkpoint and opens its log, and
/// a suffix step's certification commits with its reply lost, so the duties hold no read and no Publish is
/// unsettled. The record the next View shows keeps the tenure, the cut and the tenure's suffix, and names a
/// checkpoint the tenure never published, in another slot. The open stops there: the duties take no such record for
/// their read, and no shard write follows over it.
#[test]
fn a_cold_tenures_view_behind_a_failed_step_of_a_checkpoint_it_never_published_stops_the_open() {
    staged_fresh(fresh_store(), |mut stage| {
        let unanswered = Unanswered::over(&stage.store, Arm::Timeout { commit: true });
        let armed = Rc::clone(&unanswered.armed);
        let mut duties = capturing_on(&stage, unanswered, MemLog::default());
        // Each job runs at the end of the turn that submitted it, so the turn sees a step before its store calls.
        duties.lane.inline_mut().defer();
        let (storage, store) = (stage.storage, stage.store.clone());
        let commits = || store.0.borrow().commit_count(&Key::Shard(shard()));
        let mut filling: Filling<'_> = None;
        let (mut cold, mut filled, mut planted) = (None, None, None);
        let (mut refused, mut held) = (None, None);
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                cold.get_or_insert(owner.warm_layout().is_none());
                let exit = duties.turn(owner, now);
                if log_open(storage) && filled.is_none() {
                    filled = fill_step(owner, storage, &mut filling, 9);
                }
                if refused.is_none()
                    && let Some(refusal) = duties.step_refusal
                {
                    refused = Some(refusal);
                    held = Some((
                        duties.read.is_some(),
                        duties.unsettled.is_some(),
                        duties.open,
                    ));
                }
                // A submitted step whose log holds a durable end above its certified one certifies first.
                let certifies = storage
                    .with_suffix(|log| log.durable() > log.recorded().certified)
                    .unwrap_or(false);
                let arms = planted.is_none() && duties.stepping && certifies;
                armed.set(arms);
                let before = shard_record(&store);
                while duties.lane.inline_mut().release_deferred() {}
                if arms {
                    assert!(
                        !armed.get(),
                        "premise: the step's first shard write took the arm"
                    );
                    let own = before.checkpoint.expect("premise: the tenure published");
                    assert_eq!(duties.wrote, [own], "premise: the tenure's own checkpoint");
                    let session = owner.tenure().get();
                    let certified = |record: &ShardRecord| {
                        let chain = record.ancestry.as_slice().to_vec();
                        assert!(chain.iter().all(|suffix| suffix.session == session));
                        chain.last().map(|suffix| suffix.certified)
                    };
                    assert!(
                        certified(&shard_record(&store)) > certified(&before),
                        "premise: the certification committed"
                    );
                    let staged = pass_slot(&duties);
                    let unwritten = (0..layout().slots)
                        .find(|&slot| slot != own.slot && Some(slot) != staged)
                        .expect("premise: a slot the tenure wrote no checkpoint to");
                    replaced_record(&store, |record| {
                        record.checkpoint = Some(NamedCheckpoint {
                            slot: unwritten,
                            session,
                            capture: u32::MAX,
                            units: 1,
                        });
                    });
                    planted = Some((now, commits()));
                }
                ended.set(planted.is_some_and(|(at, _)| now >= at + 6 * VIEW_US));
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(cold, Some(true), "premise: the tenure attached cold");
        assert_eq!(
            filled,
            Some(Ok(())),
            "premise: a FILL entered the tenure's suffix"
        );
        let (_, planted) = planted.expect("premise: a step's certification was due");
        assert_eq!(
            (refused, held),
            (
                Some(WriteRefused::Store(StoreError::Unknown)),
                Some((false, false, Open::Opened))
            ),
            "premise: the step ended on the lost reply, with no read held and no Publish unsettled"
        );
        assert_eq!(
            (duties.open, commits()),
            (Open::Stopped, planted),
            "the View that names a checkpoint the tenure never published stops the open, and no shard write follows"
        );
    });
}

/// LOAD-BEFORE-CHAIN reads the record's ancestry on a View that returns a cold tenure's open to its Confirm. The
/// tenure's first Publish commits with its reply lost, so the open returns to its View with that Publish's name
/// kept. The record that View shows names that checkpoint at its cut and holds a predecessor's suffix, certified
/// at its start, that no load of this tenure read. The open stops there: no Confirm writes the record back, and no
/// suffix of the tenure is reserved behind the predecessor's.
#[test]
fn a_cold_tenures_retry_view_of_a_predecessors_suffix_behind_its_own_checkpoint_stops_the_open() {
    staged_over(unnamed_volume(), |mut stage| {
        let unanswered = Unanswered::over(&stage.store, Arm::Timeout { commit: true });
        let armed = Rc::clone(&unanswered.armed);
        let mut duties = capturing_on(&stage, unanswered, MemLog::default());
        let (storage, store) = (stage.storage, stage.store.clone());
        let commits = || store.0.borrow().commit_count(&Key::Shard(shard()));
        let (mut cold, mut submitted, mut planted) = (None, None, None);
        let (mut refusal, mut behind) = (None, None);
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                cold.get_or_insert(owner.warm_layout().is_none());
                let exit = duties.turn(owner, now);
                let session = owner.tenure().get();
                let capture = duties.capture.as_ref().unwrap();
                refusal = refusal.or(capture.refusal);
                if submitted.is_none()
                    && let Pass::Proving { staged, .. } = &capture.pass
                {
                    submitted = Some(staged.named());
                    armed.set(true);
                }
                // The lane ran the Publish, which committed with its reply lost; the duties adopt it next turn.
                let ran = matches!(capture.pass, Pass::Publishing { .. }) && !armed.get();
                if planted.is_none() && ran {
                    let own = shard_record(&store);
                    assert_eq!(own.checkpoint, submitted, "premise: the Publish committed");
                    assert!(
                        own.ancestry.as_slice().is_empty(),
                        "premise: an empty chain"
                    );
                    let predecessor = Suffix {
                        session: session - 2,
                        start: own.cut,
                        certified: own.cut,
                        end: own.cut + 1,
                    };
                    rewrite::<ShardRecord>(&store, Key::Shard(shard()), |record| ShardRecord {
                        ancestry: Ancestry::new(&[predecessor]).unwrap(),
                        ..record
                    });
                    planted = Some((now, commits(), predecessor));
                }
                // The first chain the record holds with a suffix of the tenure behind the predecessor's.
                let chain = shard_record(&store).ancestry;
                let reserved = (chain.as_slice().iter()).any(|suffix| suffix.session == session);
                if planted.is_some() && behind.is_none() && reserved {
                    behind = Some(chain.as_slice().to_vec());
                }
                ended.set(planted.is_some_and(|(at, ..)| now >= at + 6 * VIEW_US));
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(cold, Some(true), "premise: the tenure attached cold");
        assert_eq!(
            refusal,
            Some(WriteRefused::Store(StoreError::Unknown)),
            "premise: the first Publish's reply was lost"
        );
        let (_, planted, predecessor) = planted.expect("premise: the first Publish ran");
        assert_eq!(
            behind, None,
            "no suffix of the tenure is reserved behind {predecessor:?}, which no load of the tenure read"
        );
        assert_eq!(
            (duties.open, commits()),
            (Open::Stopped, planted),
            "the View of the predecessor's suffix stops the open, and no Confirm writes the record back"
        );
        assert!(!log_open(storage), "no log opens");
    });
}

/// Another writer's change of the shard record after the open, here a spare designation, reaches the duties through
/// a view; the pass's Publish conditions on that newer read and commits, keeping the designation. The helpers hold
/// the encode's terminal until a view after the designation landed.
#[test]
fn a_publish_conditions_on_a_newer_view_of_the_tenure() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = capture_duties(&stage);
        let store = stage.store.clone();
        let spare = (
            crate::failover::records::VolumeId::new("vol-5ba7e").unwrap(),
            Host::new(SPARE).unwrap(),
        );
        let mut designated = None;
        let ended = Cell::new(false);
        PARK_RECOVERY.with(|park| park.set(true));
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                let capture = duties.capture.as_ref().unwrap();
                if designated.is_none() && matches!(capture.pass, Pass::Walking { .. }) {
                    replaced_record(&store, |record| record.spare = Some(spare));
                    designated = Some(duties.view_at);
                }
                let viewed = designated.is_some_and(|at| duties.view_at > at + VIEW_US);
                if viewed && matches!(capture.pass, Pass::Encoding { .. }) {
                    owner.release_parked();
                }
                ended.set(capture.published == 1 && matches!(capture.pass, Pass::Idle));
                exit
            },
        );
        PARK_RECOVERY.with(|park| park.set(false));
        assert_eq!(served.exit, Exit::Stopped);
        let capture = duties.capture.as_ref().unwrap();
        assert_eq!((capture.refused, capture.abandoned), (0, 0));
        assert!(duties.here().quarantined().is_empty(), "no slot was spent");
        assert_eq!(shard_record(&stage.store).spare, Some(spare));
    });
}

#[test]
fn a_publish_that_loses_its_condition_to_a_write_back_is_followed_by_one_that_commits() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = capture_duties(&stage);
        let store = stage.store.clone();
        let mut written = false;
        let mut refused = None;
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                let capture = duties.capture.as_ref().unwrap();
                if !written && matches!(capture.pass, Pass::Proving { .. }) {
                    replaced_record(&store, |_| {});
                    written = true;
                }
                refused = refused.or(capture.refusal);
                ended.set(capture.published == 1 && matches!(capture.pass, Pass::Idle));
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let condition = StoreError::Refused(Refusal::Condition);
        assert_eq!(refused, Some(WriteRefused::Store(condition)));
        assert_eq!(duties.open, Open::Opened, "the owner serves on");
    });
}

/// A pass whose views fail to read the shard record waits in `Proving` with its stage and sends no Publish; once a
/// view reads the tenure again, the same pass publishes. The helpers hold the encode's terminal until a failed view
/// has landed, so the pass reaches `Proving` while the views fail.
#[test]
fn a_proved_pass_waits_while_views_fail_and_publishes_after() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let unanswered = Unanswered::over(&stage.store, Arm::Hold);
        let blind = Rc::clone(&unanswered.blind);
        let client = Client::open(unanswered, MemLog::default()).unwrap();
        let mut duties = Duties::new(
            (
                &HostGate::qualified(),
                crate::failover::reconcile::StandbyGate::qualified(),
            ),
            Lane::inline(client, stage.storage),
            records(),
            None,
            bounds(),
            periods(),
        )
        .capturing(policy(), EngineBudget::unlimited())
        .unwrap();
        let store = stage.store.clone();
        let mut waited = None::<(u64, usize)>;
        let mut published_blind = false;
        let ended = Cell::new(false);
        PARK_RECOVERY.with(|park| park.set(true));
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                let capture = duties.capture.as_ref().unwrap();
                let encoding = matches!(capture.pass, Pass::Encoding { .. });
                if waited.is_none() && encoding {
                    blind.set(true);
                    if !duties.viewed_tenure {
                        owner.release_parked();
                    }
                }
                let proving = matches!(capture.pass, Pass::Proving { .. });
                if waited.is_none() && proving {
                    assert!(!duties.viewed_tenure);
                    let commits = store.0.borrow().commit_count(&Key::Shard(shard()));
                    waited = Some((now, commits));
                }
                published_blind |= blind.get() && matches!(capture.pass, Pass::Publishing { .. });
                if let Some((since, commits)) = waited
                    && blind.get()
                    && now >= since + VIEW_US / 2
                {
                    assert!(proving, "the pass kept its stage");
                    assert_eq!(store.0.borrow().commit_count(&Key::Shard(shard())), commits);
                    blind.set(false);
                }
                ended.set(capture.published == 1 && matches!(capture.pass, Pass::Idle));
                exit
            },
        );
        PARK_RECOVERY.with(|park| park.set(false));
        assert_eq!(served.exit, Exit::Stopped);
        assert!(
            waited.is_some(),
            "the pass reached Proving while views failed"
        );
        assert!(!published_blind, "no Publish was sent while views failed");
        assert_eq!(duties.capture.as_ref().unwrap().abandoned, 0);
    });
}

/// A proved pass waits while the lane holds a page job: an INVALIDATE held on the turn the pass would publish sends
/// its page job first, and the Publish goes out on a later turn, so a page job stays the lane's one outstanding job.
#[test]
fn a_proved_pass_waits_for_the_adoption_of_a_page_job() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = capture_duties(&stage);
        let mut invalidated = None;
        let mut paged_while_proving = false;
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let proving = matches!(duties.capture.as_ref().unwrap().pass, Pass::Proving { .. });
                if invalidated.is_none() && proving && duties.lane.outstanding() == 0 {
                    let mut budget = WorkBudget::new(1 << 20);
                    let interval = Interval::new(CacheVersion(3), CacheVersion(5)).unwrap();
                    let held = owner.invalidate_interval(&object_key(4), interval, 2, &mut budget);
                    invalidated = Some(held.is_ok());
                }
                let exit = duties.turn(owner, now);
                assert!(
                    !duties.paging || duties.lane.outstanding() == 1,
                    "a page job beside another unadopted job"
                );
                paged_while_proving |=
                    duties.paging && invalidated.is_some() && published(&duties) == 0;
                let capture = duties.capture.as_ref().unwrap();
                ended.set(capture.published == 1 && matches!(capture.pass, Pass::Idle));
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(invalidated, Some(true));
        assert!(
            paged_while_proving,
            "the page job went out before the Publish"
        );
        assert_eq!(duties.capture.as_ref().unwrap().abandoned, 0);
    });
}

#[test]
fn a_budget_below_the_copys_first_reservation_is_refused_before_the_tenure_serves() {
    use crate::storage::checkpoint::Cut;
    staged_over(warm_volume_certified(0), |stage| {
        let first = Cut::new().turn_reserve();
        let under = |budget: usize| {
            let client = Client::open(stage.store.clone(), MemLog::default()).unwrap();
            Duties::new(
                (
                    &HostGate::qualified(),
                    crate::failover::reconcile::StandbyGate::qualified(),
                ),
                Lane::inline(client, stage.storage),
                records(),
                None,
                bounds(),
                periods(),
            )
            .capturing(policy(), EngineBudget::new(budget))
        };
        let Err(refused) = under(first - 1) else {
            panic!("the duties admitted a budget one byte short of the first reservation");
        };
        assert_eq!(refused.cause, CaptureRefusal::Budget);
        assert!(
            refused.duties.capture.is_none(),
            "the duties keep no policy"
        );
        let admitted = under(first).expect("the budget holds the copy's first reservation");
        assert_eq!(admitted.capture.as_ref().unwrap().budget.limit(), first);
        assert!(stage.owner.is_some(), "no serve took the owner");
    });
}

#[test]
fn a_side_list_below_the_snapshot_is_refused_before_the_tenure_serves() {
    staged_over(warm_volume_certified(0), |stage| {
        let sized = |bounds: (usize, usize), q_cap: usize| {
            capturing_over(&stage, policy_sized(1_000_000, bounds, q_cap))
        };
        for (bounds, least) in [((4096, 4096), 4096), ((4096, 64), 64), ((64, 4096), 64)] {
            let Err(refused) = sized(bounds, least - 1) else {
                panic!(
                    "{bounds:?}: the duties admitted a side list of {} entries",
                    least - 1
                );
            };
            assert_eq!(refused.cause, CaptureRefusal::SideList, "{bounds:?}");
            assert!(
                refused.duties.capture.is_none(),
                "{bounds:?}: the duties keep no policy"
            );
            let admitted = sized(bounds, least);
            assert!(
                admitted.is_ok_and(|duties| duties.capture.is_some()),
                "{bounds:?}: a side list of {least} entries holds the snapshot"
            );
        }
        ADMIT_SIDE_LIST.with(|admit| admit.set(true));
        let planted = sized((4096, 4096), 2);
        ADMIT_SIDE_LIST.with(|admit| admit.set(false));
        assert!(planted.is_ok(), "the plant admits a side list of two");
        assert!(stage.owner.is_some(), "no serve took the owner");
    });
}

/// A proved pass waits while the lane holds a listing: a listing submitted on the turn the pass would publish stays
/// the lane's one outstanding job until its completion is adopted, and the Publish goes out on a later turn to an
/// idle lane. So a view that falls due waits behind one lane job, the listing or the Publish, which is the delay
/// POLL-WITHIN-WINDOW admits periods against.
#[test]
fn a_proved_pass_waits_for_the_adoption_of_a_listing() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let client = Client::open(stage.store.clone(), MemLog::default()).unwrap();
        let plane = Plane(Box::new(Listing::new(&Events::default())));
        let mut duties = Duties::new(
            (
                &HostGate::qualified(),
                crate::failover::reconcile::StandbyGate::qualified(),
            ),
            Lane::inline(client, stage.storage),
            records(),
            Some(plane),
            bounds(),
            periods(),
        )
        .capturing(policy(), EngineBudget::unlimited())
        .unwrap();
        let store = stage.store.clone();
        let mut listing = None::<(u64, usize)>;
        let mut waited = false;
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let proving = matches!(duties.capture.as_ref().unwrap().pass, Pass::Proving { .. });
                let idle = duties.plane.is_some() && duties.lane.outstanding() == 0;
                if listing.is_none() && proving && idle {
                    duties.listing_at = now;
                    duties.lane.inline_mut().hold();
                    let commits = store.0.borrow().commit_count(&Key::Shard(shard()));
                    listing = Some((now, commits));
                }
                let exit = duties.turn(owner, now);
                let capture = duties.capture.as_ref().unwrap();
                assert!(
                    !matches!(capture.pass, Pass::Publishing { .. })
                        || duties.lane.outstanding() == 1,
                    "a Publish beside another unadopted job"
                );
                if let Some((at, commits)) = listing {
                    if now < at + VIEW_US / 2 {
                        assert!(duties.plane.is_none(), "the listing is unadopted");
                        assert!(
                            matches!(capture.pass, Pass::Proving { .. }),
                            "the pass kept its stage"
                        );
                        assert_eq!(store.0.borrow().commit_count(&Key::Shard(shard())), commits);
                        waited = true;
                    } else {
                        while duties.lane.inline_mut().release() {}
                    }
                }
                ended.set(capture.published == 1 && matches!(capture.pass, Pass::Idle));
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert!(waited, "the listing and the proved pass shared a turn");
        assert_eq!(published(&duties), 1);
        assert_eq!(duties.capture.as_ref().unwrap().abandoned, 0);
    });
}

/// A second `capturing` keeps the first policy, budget, pass and counts.
#[test]
fn a_second_capturing_call_keeps_the_first() {
    staged_over(warm_volume_certified(0), |stage| {
        let mut duties = capture_duties(&stage);
        let capture = duties.capture.as_mut().unwrap();
        (capture.refused, capture.abandoned, capture.start_at) = (2, 3, 7);
        let duties = duties
            .capturing(policy_every(1), EngineBudget::new(0))
            .unwrap();
        let capture = duties.capture.as_ref().unwrap();
        assert_eq!(
            (capture.refused, capture.abandoned, capture.start_at),
            (2, 3, 7)
        );
        assert_eq!(capture.budget.limit(), EngineBudget::unlimited().limit());
    });
}

/// Runs one pass of a warm tenure under `budget` and returns the cut's input bytes and the stage's unit count, or
/// the refused and abandoned counts once the pass ended unstaged.
fn pass_under(budget: EngineBudget) -> Result<(usize, usize), (u64, u64)> {
    staged_over(warm_volume_certified(0), |mut stage| {
        let client = Client::open(stage.store.clone(), MemLog::default()).unwrap();
        let mut duties = Duties::new(
            (
                &HostGate::qualified(),
                crate::failover::reconcile::StandbyGate::qualified(),
            ),
            Lane::inline(client, stage.storage),
            records(),
            None,
            bounds(),
            periods(),
        )
        .capturing(policy(), EngineBudget::unlimited())
        .unwrap();
        duties.capture.as_mut().unwrap().budget = budget;
        let mut input = None;
        let result = Cell::new(None);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if result.get().is_some() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                let capture = duties.capture.as_ref().unwrap();
                match &capture.pass {
                    Pass::Walked { input: bytes, .. } => input = Some(*bytes),
                    Pass::Writing { staged, .. } => {
                        result.set(Some(Ok((input.unwrap(), staged.units().len()))));
                    }
                    Pass::Idle if capture.refused + capture.abandoned > 0 => {
                        result.set(Some(Err((capture.refused, capture.abandoned))));
                    }
                    _ => {}
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        result.get().unwrap()
    })
}

/// The walk's copy of the cut and the encode's units count together against the capture budget: a budget one byte
/// short of the cut ends the pass abandoned in the walk, and one byte short of the cut and its units refuses the
/// stage, each before any unit write.
#[test]
fn a_cut_and_its_units_past_the_budget_end_the_pass_unstaged() {
    let (input, units) = pass_under(EngineBudget::unlimited()).expect("an unlimited pass stages");
    let per_unit = UNIT_LEN + size_of::<Box<[u8; UNIT_LEN]>>() + size_of::<bool>();
    let staged = input + units * per_unit;
    assert_eq!(
        pass_under(EngineBudget::new(staged)).map(|(_, units)| units),
        Ok(units)
    );
    assert_eq!(pass_under(EngineBudget::new(staged - 1)), Err((1, 0)));
    assert_eq!(pass_under(EngineBudget::new(input - 1)), Err((0, 1)));
}

/// A layout of the warm fixture's prefix length with another slot width.
fn relaid_layout() -> crate::failover::records::Layout {
    crate::failover::records::Layout {
        slot_units: 4,
        entries: 3 * crate::failover::records::UNIT_ENTRIES as u32,
        ..layout()
    }
}

/// Runs a warm tenure over `store` until `until` holds or the open stopped and four view periods passed, calling
/// `each` after every turn, and returns the duties' open, the shard-record commits and whether a pass left `Idle`.
fn run_over(
    stage: &mut Stage<'_>,
    store: Unanswered,
    records: super::Records<'static>,
    mut each: impl FnMut(&mut Duties<'_, Unanswered, MemLog, TestPlatform>, &mut TestOwner<'_>, u64),
) -> (Open, usize, bool) {
    let client = Client::open(store, MemLog::default()).unwrap();
    let mut duties = Duties::new(
        (
            &HostGate::qualified(),
            crate::failover::reconcile::StandbyGate::qualified(),
        ),
        Lane::inline(client, stage.storage),
        records,
        None,
        bounds(),
        periods(),
    )
    .capturing(policy(), EngineBudget::unlimited())
    .unwrap();
    let commits = stage.store.0.borrow().commit_count(&Key::Shard(shard()));
    let mut moved = false;
    let stopped = Cell::new(None::<u64>);
    let ended = Cell::new(false);
    let (served, _) = stage.serve_until(
        |_, _, stop| {
            if ended.get() {
                stop.store(true, Ordering::Release);
            }
        },
        |owner, now| {
            let exit = duties.turn(owner, now);
            each(&mut duties, owner, now);
            moved |= !matches!(duties.capture.as_ref().unwrap().pass, Pass::Idle);
            if duties.open == Open::Stopped && stopped.get().is_none() {
                stopped.set(Some(now));
            }
            ended.set(stopped.get().is_some_and(|at| now >= at + 4 * VIEW_US));
            exit
        },
    );
    assert_eq!(served.exit, Exit::Stopped);
    let after = stage.store.0.borrow().commit_count(&Key::Shard(shard()));
    (duties.open, after - commits, moved)
}

/// A warm tenure whose first view shows another slot width than the warm load read under, at the same prefix length,
/// stops the open before the set is built: no Confirm, no pass and no shard-record write.
#[test]
fn a_view_of_another_slot_layout_than_the_warm_load_stops_the_open() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let store = Unanswered::over(&stage.store, Arm::Hold);
        store.relaid.set(Some(relaid_layout()));
        let (open, commits, moved) = run_over(&mut stage, store, records(), |duties, _, _| {
            assert!(
                !matches!(duties.possible, super::Set::Here(_)) || duties.open != Open::Stopped
            );
        });
        assert_eq!((open, commits, moved), (Open::Stopped, 0, false));
    });
}

/// A view whose volume record's layout differs from the one the set was built under, read while a pass walks, stops
/// the open; the pass ends abandoned at its first unit command and publishes nothing.
#[test]
fn a_later_view_of_another_layout_stops_the_open_and_the_pass() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let store = Unanswered::over(&stage.store, Arm::Hold);
        let relaid = Rc::clone(&store.relaid);
        let shared = stage.store.clone();
        let mut abandoned = 0;
        let mut walked = None;
        PARK_RECOVERY.with(|park| park.set(true));
        let (open, commits, _) = run_over(&mut stage, store, records(), |duties, owner, _| {
            let capture = duties.capture.as_ref().unwrap();
            if walked.is_none() && matches!(capture.pass, Pass::Walking { .. }) {
                relaid.set(Some(relaid_layout()));
                walked = Some(shared.0.borrow().commit_count(&Key::Shard(shard())));
            }
            if duties.open == Open::Stopped {
                owner.release_parked();
            }
            assert!(!matches!(capture.pass, Pass::Publishing { .. }));
            abandoned = capture.abandoned;
        });
        PARK_RECOVERY.with(|park| park.set(false));
        assert_eq!(open, Open::Stopped);
        assert_eq!(abandoned, 1, "the pass ended abandoned");
        let before = walked.expect("a pass walked");
        assert_eq!(
            shared.0.borrow().commit_count(&Key::Shard(shard())),
            before,
            "no shard-record write after the walk's start"
        );
        assert!(commits >= 1);
    });
}

/// A withdrawal of the owner while a pass waits in `Proving` ends the pass abandoned with its slot quarantined and
/// no Publish, and starts no later pass.
#[test]
fn a_withdrawal_before_the_publish_ends_the_pass_unpublished() {
    use crate::failover::serving::{Cause, Event};
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = capture_duties(&stage);
        let store = stage.store.clone();
        let mut withdrawn = None;
        let mut slot = None;
        let (mut idle_again, mut started_after) = (false, false);
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                let capture = duties.capture.as_ref().unwrap();
                if withdrawn.is_none()
                    && let Pass::Proving { staged, .. } = &capture.pass
                {
                    slot = Some(staged.slot());
                    owner.authority_event(Event::Withdraw(Cause::Unheld), now);
                    let commits = store.0.borrow().commit_count(&Key::Shard(shard()));
                    withdrawn = Some((now, commits));
                }
                let finished = capture.abandoned == 1 && matches!(capture.pass, Pass::Idle);
                started_after |= idle_again && !matches!(capture.pass, Pass::Idle);
                idle_again |= finished;
                ended.set(idle_again && withdrawn.is_some_and(|(at, _)| now >= at + 2 * VIEW_US));
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let (_, commits) = withdrawn.expect("the pass reached Proving");
        assert_eq!(store.0.borrow().commit_count(&Key::Shard(shard())), commits);
        let capture = duties.capture.as_ref().unwrap();
        assert_eq!((capture.published, capture.abandoned), (0, 1));
        assert!(
            !started_after,
            "no pass started after the withdrawn one ended"
        );
        assert!(duties.here().quarantined().contains(&slot.unwrap()));
        assert!(
            capture.kept.is_empty(),
            "the halted pass freed the stage's buffers"
        );
    });
}

/// The addresses of `units`, unit 0 first.
fn addresses(units: &[Box<[u8; UNIT_LEN]>]) -> Vec<*const u8> {
    units.iter().map(|unit| unit.as_ptr()).collect()
}

/// The tenure keeps the unit buffers of a published stage between passes, and the next pass's stage writes into
/// them: its units lie at the addresses of the last stage's. Once the owner's authority withdraws, the next turn
/// that adopts a view frees them, with no pass running.
#[test]
fn a_pass_writes_into_the_units_the_last_pass_kept_and_a_withdrawal_frees_them() {
    use crate::failover::serving::{Cause, Event};
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = capture_duties(&stage);
        let mut stages: Vec<Vec<*const u8>> = Vec::new();
        let mut kept_between = Vec::new();
        let mut withdrawn = None;
        let mut freed = None;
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
                let capture = duties.capture.as_ref().unwrap();
                if let Pass::Writing { staged, .. } = &capture.pass
                    && stages.len() == capture.published as usize
                {
                    stages.push(addresses(staged.units()));
                }
                if matches!(capture.pass, Pass::Idle)
                    && capture.published as usize > kept_between.len()
                {
                    kept_between.push(addresses(&capture.kept));
                }
                if withdrawn.is_none()
                    && capture.published == 2
                    && matches!(capture.pass, Pass::Idle)
                {
                    owner.authority_event(Event::Withdraw(Cause::Unheld), now);
                    withdrawn = Some(now);
                }
                if let Some(at) = withdrawn
                    && freed.is_none()
                    && capture.kept.is_empty()
                {
                    freed = Some(now - at);
                }
                assert!(withdrawn.is_none() || capture.published == 2);
                ended.set(withdrawn.is_some_and(|at| now >= at + 2 * VIEW_US));
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(stages.len(), 2);
        assert!(!stages[0].is_empty());
        assert_eq!(
            kept_between[0], stages[0],
            "the tenure keeps the first stage's buffers"
        );
        assert_eq!(stages[1], stages[0], "the second stage writes into them");
        let freed = freed.expect("the withdrawal freed the kept buffers");
        assert!(freed <= VIEW_US, "freed {freed} us after the withdrawal");
        assert!(matches!(duties.capture.as_ref().unwrap().pass, Pass::Idle));
    });
}

/// A walk turn checks the copy's chunks with the kept unit buffers' bytes against the capture budget: a budget that
/// holds the copy, one more chunk and those bytes walks with the buffers kept, a budget one byte short of the copy
/// and those bytes walks once the buffers yield them, and a budget short of the copy alone ends the walk abandoned.
/// A walk with the buffers charged refuses the chunk that a walk with them yielded reserves.
#[test]
fn a_walk_counts_the_kept_units_against_the_capture_budget() {
    use super::capture::{Walked, turn_budget, walk_turn};
    use crate::storage::checkpoint::{Cut, PER_UNIT};
    staged_over(warm_volume_certified(0), |stage| {
        let storage = stage.storage;
        // Walks the storage's membership from an empty copy under `budget` with `kept` bytes of unit buffers held,
        // as `Duties::walk` does, or with the kept bytes charged on every turn when `pinned`.
        let walk = |budget: usize, mut kept: usize, pinned: bool| {
            let mut policy = policy();
            let counter = storage
                .try_start_capture(&mut policy, 1_000_000_000, false, false, true)
                .unwrap()
                .unwrap()
                .counter;
            let (budget, mut cut, mut yielded) = (EngineBudget::new(budget), Cut::new(), false);
            let outcome = loop {
                let mut charged = budget;
                let held = match pinned {
                    true => charged.charge(kept).map(|()| charged).ok(),
                    false => turn_budget(budget, kept, &cut),
                };
                let held = held.unwrap_or_else(|| {
                    (yielded, kept) = (true, 0);
                    budget
                });
                match walk_turn(storage, held, counter, cut) {
                    Walked::More(more) => cut = more,
                    Walked::Done(done, input) => break Ok((done.len(), input)),
                    Walked::Abandoned { .. } => break Err(()),
                }
            };
            storage.finish_capture(&mut policy, counter).unwrap();
            (outcome, yielded)
        };
        let (walked, yielded) = walk(usize::MAX, 0, false);
        let (members, input) = walked.unwrap();
        assert!(members > 0 && !yielded);
        let (kept, chunk) = (3 * PER_UNIT, 8192 * size_of::<u64>());
        assert_eq!(
            walk(input + chunk + kept, kept, false),
            (Ok((members, input)), false)
        );
        assert_eq!(
            walk(input + kept - 1, kept, false),
            (Ok((members, input)), true)
        );
        assert_eq!(walk(input + kept - 1, kept, true), (Err(()), false));
        assert_eq!(walk(input - 1, kept, false).0, Err(()));
        assert_eq!(walk(input - 1, 0, false), (Err(()), false));
    });
}

#[test]
fn a_walk_that_takes_the_kept_units_bytes_waits_for_their_discard_to_land() {
    use crate::storage::checkpoint::{Cut, PER_UNIT};
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = capture_duties(&stage);
        PARK_RECOVERY.with(|park| park.set(true));
        let (mut planted, mut waited, mut landed, mut reserved) = (false, 0u32, false, false);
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
                let capture = duties.capture.as_mut().unwrap();
                if matches!(capture.pass, Pass::Encoding { .. }) {
                    owner.release_parked();
                }
                if !planted && capture.published == 1 && matches!(capture.pass, Pass::Idle) {
                    assert!(
                        !capture.kept.is_empty(),
                        "the tenure kept the stage's units"
                    );
                    let kept = capture.kept.len() * PER_UNIT;
                    capture.spare = Cut::new();
                    capture.budget = EngineBudget::new(Cut::new().turn_reserve() + kept - 1);
                    planted = true;
                } else if planted && !landed && capture.kept.is_empty() {
                    let Pass::Walking { cut, .. } = &capture.pass else {
                        panic!("the walk waits in place: {:?}", capture.pass);
                    };
                    assert_eq!(
                        cut.bytes(),
                        0,
                        "the copy reserves a chunk once the helpers freed the units"
                    );
                    waited += 1;
                    if waited == 64 {
                        owner.release_parked();
                        landed = true;
                    }
                } else if landed {
                    reserved |= match &capture.pass {
                        Pass::Walking { cut, .. } => cut.bytes() > 0,
                        pass => !matches!(pass, Pass::Idle | Pass::Finishing { .. }),
                    };
                    ended.set(reserved || matches!(capture.pass, Pass::Idle));
                }
                exit
            },
        );
        PARK_RECOVERY.with(|park| park.set(false));
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(waited, 64);
        assert!(reserved, "the walk went on once the discard landed");
    });
}

pub(super) fn capturing_on<'w, S: Store>(
    stage: &Stage<'w>,
    store: S,
    log: MemLog,
) -> Duties<'w, S, MemLog, TestPlatform> {
    let client = Client::open(store, log).unwrap();
    Duties::new(
        (
            &HostGate::qualified(),
            crate::failover::reconcile::StandbyGate::qualified(),
        ),
        Lane::inline(client, stage.storage),
        records(),
        None,
        bounds(),
        periods(),
    )
    .capturing(policy(), EngineBudget::unlimited())
    .unwrap()
}

/// The watermark log fails to record the Publish's raised watermark, which withdraws the store client.
#[test]
fn a_publish_that_withdraws_the_store_client_ends_the_tenure_on_its_adoption() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let log = MemLog::default();
        let fail = Rc::clone(&log.fail);
        let mut duties = capturing_on(&stage, stage.store.clone(), log);
        let mut adopted = None;
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let exit = duties.turn(owner, now);
                let capture = duties.capture.as_ref().unwrap();
                if matches!(capture.pass, Pass::Proving { .. }) {
                    fail.set(true);
                }
                if adopted.is_none()
                    && let Some(refusal) = capture.refusal
                {
                    let ended = exit == Some(Exit::Rerun(Rerun::Withdrawn));
                    adopted = Some((refusal, ended, duties.open));
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Rerun(Rerun::Withdrawn));
        assert_eq!(
            adopted,
            Some((WriteRefused::Store(StoreError::Log), true, Open::Stopped))
        );
    });
}

/// Two Publishes each end with an unknown outcome. The settling Confirm over the view after the first commits before
/// the second pass starts, so the first Publish's late write loses its condition, and the second Publish's checkpoint
/// becomes the base.
#[test]
fn a_settling_confirm_between_two_unanswered_publishes_makes_the_second_the_base() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let store = Unanswered::over(&stage.store, Arm::Hold);
        let armed = Rc::clone(&store.armed);
        let mut duties = capturing_on(&stage, store, MemLog::default());
        let shared = stage.store.clone();
        let mut submitted = Vec::new();
        let mut released = None;
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                let capture = duties.capture.as_ref().unwrap();
                if let Pass::Proving { staged, .. } = &capture.pass
                    && submitted.last() != Some(&staged.named())
                {
                    submitted.push(staged.named());
                    armed.set(true);
                }
                if capture.abandoned == 2 && released.is_none() {
                    released = Some((shared.0.borrow_mut().release(), now));
                }
                ended.set((released.as_ref()).is_some_and(|(_, at)| now >= *at + 3 * VIEW_US));
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let (outcomes, _) = released.expect("two Publishes ended with an unknown outcome");
        assert!(
            matches!(
                outcomes[..],
                [
                    Outcome::NotCommitted(Refusal::Condition),
                    Outcome::Committed(_)
                ]
            ),
            "{outcomes:?}"
        );
        assert_ne!(submitted[0], submitted[1]);
        let second = Some(submitted[1]);
        assert_eq!(shard_record(&stage.store).checkpoint, second);
        assert_eq!(duties.open, Open::Opened);
        let base = duties.read.as_ref().map(|read| read.value().checkpoint);
        assert_eq!(base, Some(second));
    });
}

#[test]
fn a_withheld_readiness_ends_a_writing_pass() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = capture_duties(&stage);
        let storage = stage.storage;
        let mut withheld = None;
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                let capture = duties.capture.as_ref().unwrap();
                let writing = matches!(
                    capture.pass,
                    Pass::Writing {
                        unit: Unit::Write(_),
                        ..
                    }
                );
                if withheld.is_none() && writing {
                    assert_eq!(storage.withdraw(), Readiness::Withheld);
                    withheld = Some(now);
                }
                ended.set(withheld.is_some_and(|at| now >= at + 2 * VIEW_US));
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert!(withheld.is_some(), "a pass reached its unit writes");
        let capture = duties.capture.as_ref().unwrap();
        assert_eq!(step_of(&capture.pass), step_of(&Pass::Idle));
        assert_eq!((capture.published, capture.abandoned), (0, 1));
    });
}

#[test]
fn a_newer_view_naming_a_foreign_checkpoint_stops_the_open_before_a_unit_write() {
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = capture_duties(&stage);
        let store = stage.store.clone();
        let mut planted = None;
        let mut exposed = false;
        let ended = Cell::new(false);
        PARK_RECOVERY.with(|park| park.set(true));
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                let capture = duties.capture.as_ref().unwrap();
                // A suffix step may hold the set on the lane while the pass walks.
                let walking = matches!(capture.pass, Pass::Walking { .. }) && duties.set_here();
                if planted.is_none() && walking {
                    let foreign = duties.here().free_slot().expect("a free slot");
                    let session = owner.tenure().get();
                    replaced_record(&store, |record| {
                        record.checkpoint = Some(NamedCheckpoint {
                            slot: foreign,
                            session,
                            capture: u32::MAX,
                            units: 1,
                        });
                    });
                    planted = Some(now);
                }
                if planted.is_some_and(|at| now >= at + 3 * VIEW_US) {
                    owner.release_parked();
                }
                exposed |= match &capture.pass {
                    Pass::Writing { unit, .. } => *unit != Unit::Write(0),
                    Pass::Proving { .. } | Pass::Publishing { .. } => true,
                    _ => false,
                };
                let idle = matches!(capture.pass, Pass::Idle);
                ended.set(idle && planted.is_some_and(|at| now >= at + 6 * VIEW_US));
                exit
            },
        );
        PARK_RECOVERY.with(|park| park.set(false));
        assert_eq!(served.exit, Exit::Stopped);
        assert!(planted.is_some(), "a pass walked");
        assert_eq!(duties.open, Open::Stopped);
        assert!(!exposed, "no unit write followed the foreign view");
        assert_eq!(published(&duties), 0);
    });
}

/// How the capture mutex and the storage stand when the reopen's placement takes the mutex.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AtPlacement {
    /// Another holder has the mutex.
    Busy,
    /// A holder unwound with the mutex held.
    Poisoned,
    /// The owner closed.
    Closed,
    /// The capture holds the mark of the close's drain: the placement succeeds and the start after it refuses
    /// `Drained`.
    Drained,
}

/// What a capture start owed with the log reopen still due did, read directly after its turn: whether it refused every
/// later start, whether it released the kept unit buffers, what the planned pass it served was told, and whether it
/// counted a refused start.
#[derive(Debug, PartialEq, Eq)]
struct Placed {
    refused_later: bool,
    released: bool,
    planned: Option<crate::failover::planned::Published>,
    asked: bool,
    counted: bool,
}

/// Serves a capturing tenure to its first Publish, which leaves it kept unit buffers. Once the pass is idle, the
/// duties owe the log reopen, a publication and a planned capture start, and the capture's turn runs with the mutex
/// and the storage as `at` says. Returns what that turn did.
fn placement_under(at: AtPlacement) -> Placed {
    capture_turn_under(at, true).0
}

/// With `owed` set, the helper stages a log reopen, a publication, and a rolling `Asked::Start` request before the
/// capture attempt. With `owed` clear, the helper attempts capture on the first otherwise-ready turn where
/// `duties.capture_due(now) == Some(true)`. Returns what that turn did and whether `capture_due` reads `Some(true)`
/// after it.
fn capture_turn_under(at: AtPlacement, owed: bool) -> (Placed, bool) {
    use super::roll::Asked;
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = capture_duties(&stage).rolling(super::roll_tests::deadline(), 0);
        let storage = stage.storage;
        let placed = std::cell::RefCell::new(None);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if placed.borrow().is_some() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                if placed.borrow().is_some() {
                    return None;
                }
                let capture = duties.capture.as_ref().unwrap();
                let ready = capture.published == 1
                    && matches!(capture.pass, Pass::Idle)
                    && !capture.kept.is_empty()
                    && duties.open == Open::Opened
                    && duties.read.is_some()
                    && duties.set_here()
                    && !duties.writing
                    && (owed || duties.capture_due(now) == Some(true));
                if !ready {
                    return duties.turn(owner, now);
                }
                if owed {
                    duties.open_again = true;
                    let capture = duties.capture.as_mut().unwrap();
                    (capture.publish_due, capture.start_at) = (true, 0);
                    duties.rolling.as_mut().unwrap().capture = Some(Asked::Start);
                }
                let refused = duties.capture.as_ref().unwrap().refused;
                match at {
                    AtPlacement::Busy => {
                        let lost = storage.capture_lost();
                        let exit = storage.with_suffix(|_| duties.capture(owner, now));
                        assert_eq!(exit, Ok(None));
                        let lost = storage.capture_lost() - lost;
                        assert_eq!(lost, 1, "the turn's one try, lost, in the pool's count");
                    }
                    AtPlacement::Poisoned => {
                        let unwound =
                            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                storage.with_suffix(|_| {
                                    panic!("a holder unwinds with the capture mutex held")
                                })
                            }));
                        assert!(unwound.is_err());
                        assert_eq!(duties.capture(owner, now), None);
                    }
                    AtPlacement::Closed => {
                        owner.close(now);
                        assert_eq!(duties.capture(owner, now), None);
                    }
                    AtPlacement::Drained => {
                        assert!(mark_drained(storage), "the capture mutex is free");
                        assert_eq!(duties.capture(owner, now), None);
                    }
                }
                let capture = duties.capture.as_ref().unwrap();
                assert!(matches!(capture.pass, Pass::Idle), "{at:?}: a pass started");
                let roll = duties.rolling.as_ref().unwrap();
                let left = Placed {
                    refused_later: capture.start_at == u64::MAX,
                    released: capture.kept.is_empty(),
                    planned: roll.published,
                    asked: roll.capture == Some(Asked::Start),
                    counted: capture.refused != refused,
                };
                *placed.borrow_mut() = Some((left, duties.capture_due(now) == Some(true)));
                None
            },
        );
        let _ = served;
        placed
            .into_inner()
            .expect("the tenure published once and its pass went idle")
    })
}

/// Terminal: the reopen's placement under a poisoned capture mutex refuses every later start, releases the kept
/// unit buffers and tells the planned pass `Refused`, as the capture start does.
#[test]
fn a_poisoned_capture_at_the_reopen_s_placement_refuses_every_later_start() {
    assert_eq!(
        placement_under(AtPlacement::Poisoned),
        Placed {
            refused_later: true,
            released: true,
            planned: Some(crate::failover::planned::Published::Refused),
            asked: false,
            counted: false,
        }
    );
}

/// A closed owner halts the tenure before the placement: the start refuses every later start, releases the kept
/// unit buffers and tells the planned pass `Refused`.
#[test]
fn a_closed_owner_at_the_reopen_s_placement_refuses_every_later_start() {
    assert_eq!(
        placement_under(AtPlacement::Closed),
        Placed {
            refused_later: true,
            released: true,
            planned: Some(crate::failover::planned::Published::Refused),
            asked: false,
            counted: false,
        }
    );
}

/// Terminal: a start the storage refuses `Drained`, as it does once the close's drain ended a mapping, refuses every
/// later start, releases the kept unit buffers, tells the planned pass `Refused` and counts no refused start.
#[test]
fn a_drained_storage_at_the_start_refuses_every_later_start() {
    assert_eq!(
        placement_under(AtPlacement::Drained),
        Placed {
            refused_later: true,
            released: true,
            planned: Some(crate::failover::planned::Published::Refused),
            asked: false,
            counted: false,
        }
    );
}

/// Retryable: the reopen's placement that finds the capture mutex held keeps the start owed, the kept unit buffers
/// and the planned pass's request for a later turn, and raises the pool's count of lost tries by one.
#[test]
fn a_busy_capture_at_the_reopen_s_placement_keeps_the_start_owed() {
    assert_eq!(
        placement_under(AtPlacement::Busy),
        Placed {
            refused_later: false,
            released: false,
            planned: None,
            asked: true,
            counted: false,
        }
    );
}

/// Retryable: a time ceiling's read of the log that finds the capture mutex held leaves the policy due, keeps the
/// kept unit buffers, and raises the pool's count of lost tries by one.
#[test]
fn a_busy_capture_at_a_ceiling_s_read_of_the_log_keeps_the_ceiling_due() {
    let (left, due) = capture_turn_under(AtPlacement::Busy, false);
    assert_eq!(
        left,
        Placed {
            refused_later: false,
            released: false,
            planned: None,
            asked: false,
            counted: false,
        }
    );
    assert!(due, "the next turn reads the log again");
}

/// Terminal: a time ceiling's read of the log under a poisoned capture mutex goes on to the start, which refuses
/// every later start and releases the kept unit buffers.
#[test]
fn a_poisoned_capture_at_a_ceiling_s_read_of_the_log_refuses_every_later_start() {
    let (left, _) = capture_turn_under(AtPlacement::Poisoned, false);
    assert_eq!(
        left,
        Placed {
            refused_later: true,
            released: true,
            planned: None,
            asked: false,
            counted: false,
        }
    );
}

#[test]
fn a_stage_under_the_other_encoding_ends_the_pass_abandoned_with_its_slot_free_and_no_unit_write() {
    use crate::storage::device::BlockWrite;
    let refused = unit_write_of(|named, duties| {
        assert_eq!(duties.here().free_slot(), None);
        let (_, sealed) = reserved_under(named, named.session, BlockWrite::Sealed);
        sealed
    });
    assert_eq!(refused.writes, [], "no unit write reaches the device");
    assert!(refused.finishing, "the pass ends");
    assert_eq!(refused.abandoned, 1, "the pass ends abandoned");
    assert!(
        refused.free,
        "the reservation is released and the slot is free"
    );
    assert_eq!(
        refused.quarantined, [0u32; 0],
        "no unit write exposed the slot"
    );
}

#[path = "duties_capture_fallback_tests.rs"]
mod fallback_tests;

#[path = "duties_capture_run_tests.rs"]
mod run_tests;

struct UnitWritten {
    step: (u8, Option<Unit>),
    finishing: bool,
    abandoned: u64,
    free: bool,
    quarantined: Vec<u32>,
    /// `writes` records device ranges for accepted writes from the unit call through the last serving poll.
    writes: Vec<crate::storage::device::DeviceRange>,
}

fn reserved_under(
    named: NamedCheckpoint,
    session: u64,
    write: crate::storage::device::BlockWrite,
) -> (PossiblyNamed, StagedCheckpoint) {
    reserved_over(named, (session, layout()), write)
}

/// A set of `session` under the layout `over` and a stage of `named`'s capture that holds the set's reservation of
/// `named`'s slot.
fn reserved_over(
    named: NamedCheckpoint,
    (session, over): (u64, crate::failover::records::Layout),
    write: crate::storage::device::BlockWrite,
) -> (PossiblyNamed, StagedCheckpoint) {
    let checkpoint = Checkpoint {
        shard: shard(),
        session,
        capture: named.capture,
    };
    let units = units_of(checkpoint, write);
    assert_eq!(units.len(), 2, "unit 0 and one data unit");
    let mut set = PossiblyNamed::new((shard(), session), over, None);
    let staged = StagedCheckpoint::reserved_at(&mut set, checkpoint, named.slot, units);
    assert_eq!(staged.block_write(), write, "premise");
    (set, staged)
}

fn units_of(
    checkpoint: Checkpoint,
    write: crate::storage::device::BlockWrite,
) -> Vec<Box<[u8; UNIT_LEN]>> {
    use crate::storage::{CaptureEntry, Crc32c, ExtentLocator};
    let member = CaptureEntry {
        allocation: 1,
        session: checkpoint.session,
        extents: vec![ExtentLocator::new(0, 1).unwrap().bits()],
        ..CaptureEntry::default()
    };
    let mut scratch = PossiblyNamed::new((checkpoint.shard, checkpoint.session), layout(), None);
    let mut encoded = StagedCheckpoint::new(
        (Crc32c::detect(), write),
        &mut scratch,
        (checkpoint, std::slice::from_ref(&member)),
        &EngineBudget::unlimited(),
    )
    .expect("one member encodes");
    assert_eq!(encoded.block_write(), write);
    encoded.take_units()
}

fn unit_write_of(
    mut rebuild: impl FnMut(NamedCheckpoint, &mut CaptureDuties<'_>) -> StagedCheckpoint,
) -> UnitWritten {
    use crate::storage::device::sim::Captured;
    use crate::storage::device::{BlockWrite, Operation};
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = capture_duties(&stage);
        duties.step_at = u64::MAX;
        let control = stage.rounds.control.clone();
        let window = Cell::new(None::<(usize, u32)>);
        let mut ranges = Vec::new();
        let mut accepted = None;
        let mut written = None;
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                if let Some((before, rounds_left)) = window.get() {
                    if rounds_left > 0 {
                        window.set(Some((before, rounds_left - 1)));
                        return None;
                    }
                    let capture = control.capture();
                    assert!(!capture.overflow, "premise: the capture holds every write");
                    ranges = (capture.events.iter())
                        .filter_map(|event| match *event {
                            Captured::Submitted {
                                operation: Operation::Write,
                                device,
                                ..
                            } => Some(device),
                            _ => None,
                        })
                        .collect();
                    accepted = Some(control.accepted(Operation::Write) - before);
                    return Some(Exit::Stopped);
                }
                let exit = duties.turn(owner, now);
                let capture = duties.capture.as_mut().unwrap();
                let counter = match capture.pass {
                    Pass::Writing {
                        counter,
                        unit: Unit::Write(0),
                        retries: 0,
                        ..
                    } => counter,
                    _ => return exit,
                };
                let Pass::Writing { staged, .. } =
                    std::mem::replace(&mut capture.pass, Pass::Finishing { counter })
                else {
                    unreachable!("the pass writes unit 0")
                };
                assert!(!duties.stepping, "premise: no suffix step holds the set");
                assert_eq!(staged.block_write(), BlockWrite::Atomic, "premise");
                let named = staged.named();
                assert_eq!(named.session, owner.tenure().get(), "premise");
                let staged = rebuild(named, &mut duties);
                assert!(
                    duties.here().admits(&staged),
                    "premise: the set reserved it"
                );
                let abandoned = duties.capture.as_ref().unwrap().abandoned;
                control.clear_capture();
                let before = control.accepted(Operation::Write);
                let pass = duties.unit(owner, (counter, staged), (Unit::Write(0), 0), now);
                let capture = duties.capture.as_ref().unwrap();
                written = Some(UnitWritten {
                    step: step_of(&pass),
                    finishing: matches!(pass, Pass::Finishing { counter: at, .. } if at == counter),
                    abandoned: capture.abandoned - abandoned,
                    free: duties.here().free_slot() == Some(named.slot),
                    quarantined: duties.here().quarantined().to_vec(),
                    writes: Vec::new(),
                });
                duties.capture.as_mut().unwrap().pass = pass;
                window.set(Some((before, 8)));
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let written = written.expect("a pass reached its first unit write");
        assert_eq!(
            Some(ranges.len()),
            accepted,
            "premise: the capture names every write accepted from the unit call through the last serving poll"
        );
        UnitWritten {
            writes: ranges,
            ..written
        }
    })
}

fn unit_zero_of(slot: u32) -> crate::storage::device::DeviceRange {
    use crate::failover::records::FIRST_SLOT_UNIT;
    let layout = layout();
    assert!(
        slot < layout.slots,
        "premise: slot {slot} lies inside the layout"
    );
    let prefix = FIRST_SLOT_UNIT + u64::from(slot) * u64::from(layout.slot_units);
    let start = prefix * UNIT_LEN as u64;
    crate::storage::device::DeviceRange::new(start, UNIT_LEN as u32).unwrap()
}

fn unit_write_under(session: impl Fn(u64) -> u64) -> (UnitWritten, u32) {
    unit_write_over(layout(), session)
}

/// [`unit_write_of`] over a stage and a set rebuilt under the layout `over` for `session` of the pass's session.
fn unit_write_over(
    over: crate::failover::records::Layout,
    session: impl Fn(u64) -> u64,
) -> (UnitWritten, u32) {
    use crate::storage::device::BlockWrite;
    let slot = Cell::new(None);
    let written = unit_write_of(|named, duties| {
        slot.set(Some(named.slot));
        let tenure = (session(named.session), over);
        let (set, staged) = reserved_over(named, tenure, BlockWrite::Atomic);
        duties.returned(set);
        staged
    });
    (written, slot.get().expect("the rebuild ran"))
}

#[test]
fn a_stage_of_another_session_ends_the_pass_abandoned_with_no_unit_write() {
    let (refused, _) = unit_write_under(|own| own + 2);
    assert!(refused.finishing, "the pass ends as it finishes");
    assert_eq!(refused.abandoned, 1, "the pass ends abandoned");
    assert_eq!(refused.writes, [], "no unit write reaches the device");
    let (control, slot) = unit_write_under(|own| own);
    assert_eq!(
        control.step,
        (4, Some(Unit::Written(0))),
        "the control stages its unit"
    );
    assert_eq!(control.abandoned, 0, "the control's pass goes on");
    assert_eq!(
        control.writes,
        [unit_zero_of(slot)],
        "the control's one write is unit 0 of its reserved slot"
    );
}

/// [`layout`] with one entry fewer: the same units, slots and slot width, and another entry cap.
fn other_entry_cap() -> crate::failover::records::Layout {
    let other = crate::failover::records::Layout {
        entries: layout().entries - 1,
        ..layout()
    };
    assert_eq!(other.check_floor(), Ok(()), "premise: a valid layout");
    other
}

/// Appends to the stored shard record a suffix of the tenure `pair` one block longer than the delta region of
/// [`layout`], through a set under a layout whose region holds it, as a tenure under that other layout records it.
fn record_overlong_own_suffix(
    store: &Shared,
    own: crate::failover::retire::Target,
    pair: (crate::net::ownership::Shard, u64),
) {
    use crate::failover::records::{Layout, ShardRecord};
    use crate::storage::checkpoint::{required_history, reserve_unbound, suffix_start};
    let mut client = Client::open(store.clone(), MemLog::default()).unwrap();
    let read = client.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let (required, region) = required_history(read.value(), &layout());
    let wide = Layout {
        units: layout().units + required + 1,
        ..layout()
    };
    let start = suffix_start(read.value());
    let long = Suffix {
        session: pair.1,
        start,
        certified: start,
        end: start + region + 1,
    };
    let mut set = PossiblyNamed::new(pair, wide, read.value().checkpoint);
    reserve_unbound(&mut client, &mut set, (&read, own), long)
        .expect("premise: the wider layout's region holds the suffix");
}

/// `open_under` returns the final `duties.open`, `log_open(storage)`, and a per-turn trace of `duties.open` with the
/// shard record's commit count. The trace starts on the first turn that leaves `duties.open` in `Open::Stopped` or `Open::Opened`.
/// The run ends on the first turn at least `12 * VIEW_US` after the first turn.
/// For `Some(WriteRefused::Tenure)`, `storage` publishes session `owner.tenure().get() + 2` before the first turn.
/// For `Some(WriteRefused::Layout)`, `storage` records [`other_entry_cap`] as its warm layout ahead of the first turn that finds the duty in `Open::Confirming`: the duty built its set, and the lane has not run the open.
/// For `Some(WriteRefused::Manifest)`, the store's record holds an own suffix longer than the delta region before the first View.
/// The lane runs one open, which returns `refusing`, or opens for `None`.
fn open_under(refusing: Option<WriteRefused>) -> (Open, bool, Vec<(Open, usize)>) {
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = capture_duties(&stage);
        let (store, storage) = (stage.store.clone(), stage.storage);
        let (attached, session) = storage.attached_pair().expect("premise: a published pair");
        if refusing == Some(WriteRefused::Tenure) {
            storage.set_attached_pair((attached, session + 2)).unwrap();
        }
        let first = Cell::new(None::<u64>);
        let ended = Cell::new(false);
        let mut settled = Vec::new();
        let mut relaid = false;
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                if refusing == Some(WriteRefused::Manifest) && first.get().is_none() {
                    record_overlong_own_suffix(
                        &store,
                        owner.tenure().target(),
                        (attached, session),
                    );
                }
                if refusing == Some(WriteRefused::Layout)
                    && duties.open == Open::Confirming
                    && !relaid
                {
                    assert!(duties.layout.is_some(), "premise: the duty built its set");
                    storage.set_attached_layout(other_entry_cap()).unwrap();
                    relaid = true;
                }
                let exit = duties.turn(owner, now);
                assert_eq!(owner.tenure().get(), session, "premise");
                let began = first.get().unwrap_or(now);
                first.set(Some(began));
                if !settled.is_empty() || matches!(duties.open, Open::Stopped | Open::Opened) {
                    let commits = store.0.borrow().commit_count(&Key::Shard(shard()));
                    settled.push((duties.open, commits));
                }
                ended.set(now >= began + 12 * VIEW_US);
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let opens = duties.lane.inline_mut().opens();
        match refusing {
            Some(refused) => assert_eq!(
                opens,
                [Err(refused)],
                "the lane runs one open, which the storage refuses"
            ),
            None => assert_eq!(opens, [Ok(true)], "the control's lane runs one open"),
        }
        (duties.open, log_open(storage), settled)
    })
}

/// The lane's open returns `refused` and the duty stops its open with the log closed. From the turn of the stop to
/// the run's end, twelve view periods after the first turn, the open stays stopped and the shard record takes no
/// commit, and the lane ran that one open, so the duty submits no Confirm and no second open.
fn stops_the_open(refused: WriteRefused) {
    let (open, log, settled) = open_under(Some(refused));
    assert_eq!(open, Open::Stopped, "{refused:?}: the refused open stops");
    assert!(!log, "{refused:?}: the log stays closed");
    let stopped = settled.first().copied().expect("the open stopped");
    assert!(settled.len() > 1, "{refused:?}: turns follow the stop");
    assert!(
        settled.iter().all(|turn| *turn == stopped),
        "{refused:?}: the open stays stopped and the record takes no write: {settled:?}"
    );
}

#[test]
fn an_open_refused_for_its_tenure_stops_the_open_and_the_duty_submits_no_other() {
    stops_the_open(WriteRefused::Tenure);
    let (open, log, _) = open_under(None);
    assert_eq!((open, log), (Open::Opened, true), "the control opens");
}

/// The storage records another layout than the duty's set once the set is built, and the lane's open returns
/// `WriteRefused::Layout`. A retry of the open would read the same storage, so the duty stops.
#[test]
fn an_open_refused_for_its_layout_stops_the_open_and_the_duty_submits_no_other() {
    stops_the_open(WriteRefused::Layout);
}

/// The viewed record holds a suffix of the tenure longer than the delta region, and the lane's open returns
/// `WriteRefused::Manifest`. A retry of the open would read the same record, so the duty stops.
#[test]
fn an_open_refused_for_its_manifest_stops_the_open_and_the_duty_submits_no_other() {
    stops_the_open(WriteRefused::Manifest);
}

/// An opening that ends `Layout` or `Manifest` stops the open; one that ends with a store error of unknown outcome
/// returns the open to its View.
#[test]
fn a_settled_layout_or_manifest_refusal_stops_the_open_and_a_store_error_views_again() {
    staged_over(warm_volume_certified(0), |stage| {
        let rows = [
            (WriteRefused::Layout, Open::Stopped),
            (WriteRefused::Manifest, Open::Stopped),
            (WriteRefused::Store(StoreError::Unknown), Open::Viewing),
        ];
        for (refused, settled) in rows {
            let mut duties = capture_duties(&stage);
            (duties.open, duties.writing) = (Open::Opening, true);
            duties.settle((Err(refused), false), Open::Opened, 0);
            assert_eq!(duties.open, settled, "{refused:?}");
            assert!(!duties.writing, "{refused:?}: the write ended");
        }
    });
}

#[test]
fn a_settled_bounds_refusal_stops_the_open() {
    use crate::storage::checkpoint::BoundsRefusal;
    staged_over(warm_volume_certified(0), |stage| {
        let rows = [
            BoundsRefusal::Limits,
            BoundsRefusal::Margin { margin: 4, span: 5 },
            BoundsRefusal::Step { step: 5, span: 5 },
            BoundsRefusal::Region {
                step: 23,
                margin: 5,
                region: 22,
            },
        ];
        for refused in rows.map(WriteRefused::Bounds) {
            let mut duties = capture_duties(&stage);
            (duties.open, duties.writing) = (Open::Opening, true);
            duties.settle((Err(refused), false), Open::Opened, 0);
            assert_eq!(duties.open, Open::Stopped, "{refused:?}");
            assert!(!duties.writing, "{refused:?}: the write ended");
        }
    });
}

/// A warm volume admits its source's layout alone. A stage whose set is under a layout of another entry cap, with
/// the session, the reservation and the unit's address of the control, ends the pass abandoned with no unit write.
#[test]
fn a_stage_under_another_layout_ends_the_pass_abandoned_with_no_unit_write() {
    let (refused, _) = unit_write_over(other_entry_cap(), |own| own);
    assert!(refused.finishing, "the pass ends as it finishes");
    assert_eq!(refused.abandoned, 1, "the pass ends abandoned");
    assert_eq!(refused.writes, [], "no unit write reaches the device");
    let (control, slot) = unit_write_over(layout(), |own| own);
    assert_eq!(
        control.step,
        (4, Some(Unit::Written(0))),
        "the control stages its unit"
    );
    assert_eq!(control.abandoned, 0, "the control's pass goes on");
    assert_eq!(
        control.writes,
        [unit_zero_of(slot)],
        "the control's one write is unit 0 of its reserved slot"
    );
}

/// Where the duty's next open comes from: a Confirm, its own Publish, or an open that returned the log closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Origin {
    Confirm,
    Publish,
    Retry,
}

#[test]
fn the_duty_submits_each_of_its_four_opens_unrefused_under_the_attached_pair() {
    staged_fresh(fresh_store(), |mut stage| {
        let unanswered = Unanswered::over(&stage.store, Arm::Timeout { commit: true });
        let armed = Rc::clone(&unanswered.armed);
        let mut duties = capturing_on(&stage, unanswered, MemLog::default());
        let storage = stage.storage;
        let atomic = crate::storage::device::BlockWrite::Atomic;
        assert_eq!(storage.block_write(), Some(atomic), "premise");
        let (mut opens, mut origin, mut stopped) = (Vec::new(), Origin::Confirm, false);
        let (mut timed_out, mut held, mut retry_from) = (false, false, None);
        let ended = Cell::new(false);
        let (served, _) = crate::host::serve::tests::inline(|| {
            stage.serve_until(
                |_, turn, stop| {
                    if ended.get() || turn > 10_000 {
                        stop.store(true, Ordering::Release);
                    }
                },
                |owner, now| {
                    let before = (duties.open, duties.writing);
                    let due = (before == (Open::Confirming, true)
                        || before == (Open::Opening, false))
                        && opens.len() == 2
                        && !held;
                    let exit = if due {
                        held = true;
                        let turn = storage.with_suffix(|_| duties.turn(owner, now));
                        turn.expect("the capture mutex")
                    } else {
                        duties.turn(owner, now)
                    };
                    let after = (duties.open, duties.writing);
                    if after == (Open::Opening, true) && before != after {
                        opens.push((origin, now));
                    }
                    match after {
                        (Open::Confirming, _) => origin = Origin::Confirm,
                        (Open::Opened, _) => origin = Origin::Publish,
                        (Open::Opening, false) if before == (Open::Opening, true) => {
                            origin = Origin::Retry;
                            if opens.len() == 3 {
                                assert_eq!(
                                    duties.open_at,
                                    now.saturating_add(VIEW_US),
                                    "{opens:?}"
                                );
                                assert!(
                                    !duties.capture.as_ref().unwrap().publish_due,
                                    "the third open, whose record names a checkpoint and which left the log \
                                     closed, owes none on the turn it settles: {opens:?}"
                                );
                                retry_from = Some(now);
                            }
                        }
                        _ => {}
                    }
                    let capture = duties.capture.as_ref().unwrap();
                    if matches!(capture.pass, Pass::Publishing { .. }) && !timed_out {
                        timed_out = true;
                        armed.set(true);
                    }
                    stopped |= duties.open == Open::Stopped;
                    let settled = opens.len() >= 4 && after != (Open::Opening, true);
                    ended.set(stopped || settled);
                    exit
                },
            )
        });
        assert_eq!(served.exit, Exit::Stopped);
        assert!(!stopped, "the duty's open never stops: {opens:?}");
        let results = [
            Ok(false),
            Err(WriteRefused::Store(StoreError::Unknown)),
            Ok(false),
            Ok(true),
        ];
        assert_eq!(
            duties.lane.inline_mut().opens(),
            results,
            "no open is refused for its tenure, and the second ends on the store's unknown reply"
        );
        assert_eq!(
            duties.open,
            Open::Opened,
            "the duty settles its fourth open as opened: {opens:?}"
        );
        let encoded_on = duties.capture.as_ref().unwrap().encoded_on.clone();
        let here = std::thread::current().name().map(str::to_owned);
        assert_eq!(encoded_on, here, "the encode runs on the test thread");
        let origins: Vec<_> = opens.iter().map(|(origin, _)| *origin).collect();
        let four = [
            Origin::Confirm,
            Origin::Publish,
            Origin::Confirm,
            Origin::Retry,
        ];
        assert_eq!(origins, four, "{opens:?}");
        let retry_from = retry_from.expect("the third open settles unopened");
        assert!(
            opens[3].1 >= retry_from + VIEW_US,
            "{opens:?} from {retry_from}"
        );
        assert!(log_open(storage), "the retry opens the log");
    });
}

struct Planted;

impl Drop for Planted {
    fn drop(&mut self) {
        crate::host::serve::loop_tests::CAPTURES.set(false);
        crate::host::serve::loop_tests::ROUND_START.with(|observer| observer.replace(None));
    }
}

fn lose_unit(unit: u64) -> Planted {
    use crate::host::serve::loop_tests::{CAPTURES, ROUND_START};
    use crate::storage::Operation;
    use crate::storage::device::DeviceStatus;
    use crate::storage::device::sim::{Captured, Fault};
    let unreadable = Fault::Status(DeviceStatus::Nvme((2 << 9) | (0x81 << 1)));
    let planted = Planted;
    CAPTURES.set(true);
    let mut seen = 0;
    ROUND_START.with(|observer| {
        observer.replace(Some(Box::new(move |_, control| {
            let events = control.capture().events;
            for event in &events[seen..] {
                if let Captured::Submitted {
                    token,
                    operation: Operation::Read,
                    device,
                    ..
                } = *event
                    && (device.start()..device.start() + u64::from(device.byte_len()))
                        .contains(&unit)
                {
                    let _ = control.try_fault(token, unreadable);
                }
            }
            seen = events.len();
        })))
    });
    planted
}

/// The round observer requests NVMe Unrecovered Read Error for each submitted read whose byte range includes the start of the named slot's second data unit.
fn staged_over_a_lost_unit<R>(body: impl for<'w> FnOnce(Stage<'w>) -> R) -> R {
    let (store, media) = crate::host::serve::tests::warm_volume_wide();
    let named = shard_record(&store).checkpoint.expect("a named checkpoint");
    let second = layout().prefix_unit(named.slot, 2);
    let unit = second.expect("the slot's second data unit") * IO_UNIT as u64;
    let _planted = lose_unit(unit);
    staged_over((store, media), body)
}

#[test]
fn a_confirm_that_adopts_a_publish_of_unknown_outcome_ends_the_hold_of_a_lost_unit() {
    for (commit, settles) in [(true, (1, false, true)), (false, (0, true, false))] {
        staged_over_a_lost_unit(|mut stage| {
            let store = Unanswered::over(&stage.store, Arm::Timeout { commit });
            let armed = Rc::clone(&store.armed);
            let mut duties = capturing_on(&stage, store, MemLog::default());
            let (mut first, mut sent, mut adopted, mut settled) = (None, false, None, None);
            let ended = Cell::new(false);
            let (served, _) = stage.serve_until(
                |_, _, stop| {
                    if ended.get() {
                        stop.store(true, Ordering::Release);
                    }
                },
                |owner, now| {
                    first.get_or_insert((owner.replacing(), owner.lends_ahead()));
                    let settling = duties.settling.is_some();
                    let exit = duties.turn(owner, now);
                    let capture = duties.capture.as_ref().unwrap();
                    if matches!(capture.pass, Pass::Proving { .. }) && !sent {
                        sent = true;
                        armed.set(true);
                    }
                    if settling && duties.settling.is_none() && settled.is_none() {
                        settled = Some((capture.published, owner.replacing(), owner.lends_ahead()));
                    }
                    if capture.published == 1 && adopted.is_none() {
                        adopted = Some((capture.abandoned, capture.refusal, owner.replacing()));
                    }
                    ended.set(settled.is_some());
                    exit
                },
            );
            assert_eq!(served.exit, Exit::Stopped);
            assert_eq!(
                first,
                Some((true, false)),
                "premise: the load lost a data unit, the volume waits for its slot's replacement, and under the record of another tenure's checkpoint it does not lend ahead"
            );
            assert_eq!(
                settled,
                Some(settles),
                "commit {commit}: the Publish ended unknown, and the hold ended and the volume lends ahead on the turn of its settling Confirm only where that Confirm read its checkpoint named"
            );
            if commit {
                assert_eq!(
                    adopted,
                    Some((1, None, false)),
                    "the one Publish ended unknown and landed, a Confirm read its checkpoint named, and the hold ended"
                );
            }
        });
    }
}

#[test]
fn a_stopped_open_under_a_roll_leaves_the_end_of_a_tenure_with_a_lost_unit_to_the_roll() {
    staged_over_a_lost_unit(|mut stage| {
        let mut duties = capture_duties(&stage).rolling(super::roll_tests::deadline(), 0);
        let mut ends = None;
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                if ends.is_some() {
                    return None;
                }
                if !duties.roll_active() {
                    duties.capture.as_mut().unwrap().start_at = now + VIEW_US;
                    duties.roll_due |= duties.open == Open::Opened;
                    return duties.turn(owner, now);
                }
                duties.open = Open::Stopped;
                duties.rolling.as_mut().unwrap().capture = None;
                let capture = duties.capture.as_mut().unwrap();
                (capture.publish_due, capture.start_at) = (true, 0);
                let exit = duties.capture(owner, now);
                let refused_later = duties.capture.as_ref().unwrap().start_at == u64::MAX;
                ends = Some((owner.replacing(), refused_later, exit));
                ended.set(true);
                None
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(
            ends,
            Some((true, true, None)),
            "the volume waits for its slot's replacement, the stopped open refuses every later start, and the roll keeps the tenure's end"
        );
    });
}

#[test]
fn a_stopped_open_under_an_accepted_restart_leaves_the_end_of_a_tenure_with_a_lost_unit_to_the_restart()
 {
    use crate::failover::planned::Kind;
    staged_over_a_lost_unit(|mut stage| {
        let key = super::transfer_tests::key();
        let mut duties = capture_duties(&stage).requesting(key, super::roll_tests::deadline());
        let mut ends = None;
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                if ends.is_some() {
                    return None;
                }
                let record = match &duties.read {
                    Some(read) if duties.open == Open::Opened => *read.value(),
                    _ => {
                        duties.capture.as_mut().unwrap().start_at = now + VIEW_US;
                        return duties.turn(owner, now);
                    }
                };
                duties.deliver(&super::transfer_tests::sealed(&record, Kind::Restart, 1));
                duties.intake(owner, now);
                let accepted = duties.restart_accepted() && !duties.roll_active();
                duties.open = Open::Stopped;
                let capture = duties.capture.as_mut().unwrap();
                (capture.publish_due, capture.start_at) = (true, 0);
                let exit = duties.capture(owner, now);
                let refused_later = duties.capture.as_ref().unwrap().start_at == u64::MAX;
                ends = Some((accepted, owner.replacing(), refused_later, exit));
                ended.set(true);
                None
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(
            ends,
            Some((true, true, true, None)),
            "a restart is accepted and its machine has not started, the volume waits for its slot's replacement, the stopped open refuses every later start, and the restart keeps the tenure's end"
        );
    });
}

#[path = "duties_capture_side_list_tests.rs"]
mod side_list_tests;

#[path = "duties_capture_absent_pair_tests.rs"]
mod absent_pair_tests;

#[path = "duties_capture_unspent_retry_tests.rs"]
mod unspent_retry_tests;
#[path = "duties_capture_wait_tests.rs"]
mod wait_tests;
