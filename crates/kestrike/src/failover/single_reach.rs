//! The single-reach restart and fresh sequences bring the owner to the fencing boundary (FB) on a device that one
//! host alone reaches.
//!
//! - MintAfterBump: each sequence mints its fencing value from the driver's live statement after its own bump is
//!   acknowledged. Session creation requires that acknowledgment
//!   (`tests::negative_control_a_restart_that_mints_from_its_first_read_with_no_bump`).
//! - BoundTenure: the acknowledged bump records the holder's instance and the caller's execution incarnation in
//!   the write that raises `E` (`tests::a_single_reach_restart_mints_behind_its_bound_bump_and_fences_every_page`).
//! - ReachAgrees: each sequence ends with `SingleReachCheck::Statement` when the seam's build or the driver's
//!   statement differs from `Statement::SingleReach`, and with `SingleReachCheck::Mapped` when the reach the stating
//!   driver maps to differs from the shard record's reach. The restart reads the seam's build before its connect and
//!   the statement after its ready wait and before its bump; the fresh sequence reads the seam's build before its
//!   bump and the live statement at `E = 1`
//!   (`tests::each_pair_of_reach_and_statement_ends_with_the_sequences_code`,
//!   `tests::a_restart_over_a_device_that_maps_another_single_reach_refuses_before_its_bump`).
//! - ReachBeforeConnect: each sequence hands the shard record's reach to the device seam's start, which ends with
//!   `SingleReachCheck::Attach` before the device lock and the connect when the mapped device's reach differs
//!   (`storage::device::spdk::reach_tests::a_single_reach_restart_over_a_device_remapped_between_runs_refuses_before_the_device_lock`).
//! - AdmitBeforeBump: the fresh sequence checks the seam's build and evaluates attach admission for the shard
//!   record's reach before its bump. Attach admission uses only reads of the mappings and the assignment. On refusal,
//!   the fresh sequence returns the attach's code at `E = 0`
//!   (`tests::an_admission_refused_ahead_of_the_fresh_bump_leaves_e_at_zero_and_a_later_restart_takes_no_tenure`).
//! - FenceBeforeFill: each sequence returns success only after every coverage page holds a fence of its session
//!   (`tests::the_restart_crash_table_reaches_fb_again_from_the_e_it_reads`).
//! - EndsWithItsCode: a refusal ends the incarnation with its code; the next start runs the fresh sequence at `E = 0`
//!   and the restart sequence at `E > 0`, which mints the next session's fencing value after its own bump is
//!   acknowledged (NoEpochReuse)
//!   (`tests::the_fresh_crash_table_runs_fresh_at_e_zero_and_the_restart_at_e_one_with_no_marker`).
//! - NamedAtStepOne: the fresh sequence refuses `SingleReachCheck::Named` before any write when its step-1 record names
//!   a checkpoint, so `E` stays 0
//!   (`tests::a_checkpoint_read_at_e_zero_refuses_named_on_every_start_before_any_write`). A checkpoint that appears
//!   after the fresh sequence bumps `E` to 1 causes the sequence to return `SingleReachCheck::Named` at `E = 1`
//!   (`tests::single_reach_check_named_when_a_checkpoint_appears`). `Named` parks the incarnation at `E = 0` and at
//!   `E = 1`
//!   (`host::recover_reach_tests::a_fresh_record_that_names_a_checkpoint_at_e_zero_parks_with_no_write`,
//!   `host::recover_reach_tests::a_checkpoint_named_behind_the_fresh_bump_parks_at_e_one`).
//!   At `E = 1` the next restart refuses the named checkpoint as `SingleReachCheck::Unconfirmed` while the hold
//!   stands (HoldUntilConfirmed).
//! - RereadJudges: the fresh sequence rereads the shard record.
//!   A later tenure yields `Superseded`, a named checkpoint yields
//!   `Named`, journal ancestry yields `SuffixOnly`, and a failed read yields `SingleReachCheck::Reread`. `Named`,
//!   `SuffixOnly` and `Reread` park the incarnation at the bumped `E`
//!   (`tests::a_record_raced_behind_a_confirming_write_whose_reply_is_lost_ends_with_the_reread_s_check`,
//!   `tests::single_reach_check_reread_when_the_read_behind_a_refused_or_lost_confirming_write_fails`).
//! - HoldUntilConfirmed: the fresh sequence writes the hold of its attachment after its host-local record write and
//!   before its enrollment and bump, and returns `SingleReachCheck::Hold` if the hold write fails. Each sequence
//!   releases the hold after the store acknowledges the sequence's exact-version write of a record that names no
//!   checkpoint and no ancestry (the fresh confirming write, the restart's bump) and before it returns a fencing
//!   value, and returns `SingleReachCheck::Release` if the release fails. The fresh sequence returns
//!   `SingleReachCheck::SuffixOnly` in place of the release when its confirmed record names ancestry. The restart
//!   reads the hold at its local-record step, and while the hold stands it refuses a record that names a checkpoint
//!   as `SingleReachCheck::Unconfirmed`. That refusal precedes both the connect and the bump. While the hold stands,
//!   a restart whose bump committed a record naming a checkpoint or ancestry keeps the hold and returns
//!   `SingleReachCheck::Unconfirmed` before minting. The fresh sequence mints before its
//!   confirming write; the restart mints after releasing the hold. After release, a record naming a checkpoint the
//!   next restart accepts serves as its warm source
//!   (`tests::the_fresh_crash_table_runs_fresh_at_e_zero_and_the_restart_at_e_one_with_no_marker`,
//!   `tests::single_reach_check_unconfirmed_on_a_raced_name_under_the_hold`,
//!   `tests::a_restart_under_the_hold_whose_bump_committed_a_named_record_refuses_unconfirmed_and_mints_nothing`,
//!   `tests::negative_control_a_fresh_sequence_that_skips_the_hold_s_write`,
//!   `tests::negative_control_a_restart_that_ignores_the_hold`,
//!   `tests::negative_control_a_restart_that_skips_the_check_of_its_committed_record_under_the_hold`).
//! - PageCapAtStepOne: each sequence returns `SingleReachCheck::Coverage` with `FencingRefusal::PageCap` in its
//!   record step when `ShardRecord::page_cap` is below the encoded length of an empty page, by the fencing's own
//!   judgment (`Fencing::page_bytes`), which the takeover and the shared-reach restart and fresh sequences make as
//!   well ahead of their first write. Both sequences return the refusal before any write or device call
//!   (`tests::a_page_cap_below_the_empty_page_refuses_in_each_record_step_before_any_write_or_device_call`).
//! - PossibleCheckpoint: the restart refuses `SingleReachCheck::Named` before its connect when the record names a
//!   checkpoint on any of seven grounds. Three rest on the volume record's layout and stand in
//!   `restart::layout_holds`, which the takeover and the shared-reach restart call as well ahead of their first
//!   write: a slot outside the layout, a unit count of zero or above the layout's slot units, and a byte range the
//!   layout cannot address. Four rest on the capture and the session and stand here alone: a capture of zero, a
//!   session of another generation, an odd epoch, and an epoch outside `2..=2E`
//!   (`tests::a_restart_over_a_checkpoint_no_session_of_its_record_captured_refuses_before_its_connect`,
//!   `tests::a_restart_over_a_named_checkpoint_of_zero_units_refuses_before_its_connect`).
//! - WindowCeiling: each sequence refuses `SingleReachCheck::Window` in its record step when the serving window of
//!   its bounds exceeds `WINDOW_MAX_US`
//!   (`tests::a_window_above_the_ceiling_refuses_in_each_record_step_and_starts_once_corrected`).
//! - GenerationWait: the attach gate records the last close of an unlabeled tenure above generation 1 at
//!   `GENERATION_WAIT_US` past its own clock reading (`storage::volume::fence`).

use sha2::{Digest, Sha256};

use crate::failover::admission::AdmissionError;
use crate::failover::attachments::Peer;
use crate::failover::bounds::Bounds;
use crate::failover::evidence::Pair;
use crate::failover::fresh::{Activated, LocalRecords};
use crate::failover::poll::{Contradiction, Holder, contradiction};
use crate::failover::record::LocalRecord;
use crate::failover::records::{
    CreationSource, EXECUTION, Enrollment, Execution, Layout, Lineage, PastLimit, Reach, Record,
    ShardRecord, SuccessorRule, TenureBinding, VolumeRecord,
};
use crate::failover::restart::{
    self, Driver, FENCE_ROUNDS, Failed, Local, LocalSource, Restarted, bump_target, exhausted,
};
use crate::failover::retire::{Role, Target, Trigger};
use crate::host::Acquired;
use crate::net::ownership::Shard;
use crate::storage::page_coverage::{FenceRefused, Fencing};
use crate::storage::store::{
    Client, Enrolled, Key, Read, Refusal, Store, StoreError, WatermarkLog,
};
use crate::storage::{
    Fenced, ReservationLimits, Session, SessionRefusal, SpdkAttachError, StartRefusal,
};

/// WindowCeiling: the longest serving window, in microseconds, that a single-reach sequence starts with. Raising it
/// requires that `GENERATION_WAIT_US` in every build that can run a successor already covers the raised window.
/// Raising `WINDOW_MAX_US` above the [`WAIT_CEILINGS`] ceiling for [`WAIT_VERSION`] requires a new row and a new
/// version.
pub const WINDOW_MAX_US: u64 = 10_000_000;

/// GenerationWait: how far past its gate's clock reading, in microseconds, an unlabeled tenure above generation 1
/// records its last close. The displaced owner can run another build, so the wait covers the highest `WINDOW_MAX_US`
/// of every build whose owner can still run.
pub const GENERATION_WAIT_US: u64 = 20_000_000;

/// The wait's length assumes that each serving clock runs within this many parts per million of true time.
const CLOCK_RATE_PPM: u64 = 226_000;

/// The generation wait version this build writes. The [`WAIT_CEILINGS`] row of this version bounds `WINDOW_MAX_US`.
/// Raising `WINDOW_MAX_US` above that row's ceiling requires a new row and a new version. Lowering `WINDOW_MAX_US`
/// keeps the row and the version.
pub(crate) const WAIT_VERSION: u32 = 1;

/// For each version, the longest serving window in microseconds that a build declaring it starts a single-reach
/// sequence with. A row keeps its value in every later build, since an owner of an earlier build can still serve
/// up to that ceiling. The build's assertions accept a row whose value changes in place, and the literal row in
/// `rollout_tests/rule_rows.rs` holds each row to its declared value.
pub(crate) const WAIT_CEILINGS: [(u32, u64); 1] = [(1, 10_000_000)];

/// The inclusive range of versions this build reads: `GENERATION_WAIT_US` on the fastest clock outlasts the
/// [`WAIT_CEILINGS`] ceiling of each version in the range on the slowest clock. A version leaves the range when
/// `GENERATION_WAIT_US` on the fastest clock is at most that version's ceiling on the slowest clock. The range
/// contains [`WAIT_VERSION`], so a build whose `GENERATION_WAIT_US` on the fastest clock is at most the ceiling of
/// its own `WAIT_VERSION` row on the slowest clock declares a new version with a lower ceiling.
pub(crate) const WAIT_COVERS: (u32, u32) = (1, 1);

const fn ceiling(version: u32) -> Option<u64> {
    let mut at = 0;
    while at < WAIT_CEILINGS.len() {
        if WAIT_CEILINGS[at].0 == version {
            return Some(WAIT_CEILINGS[at].1);
        }
        at += 1;
    }
    None
}

const _: () = {
    let mut version = WAIT_COVERS.0;
    while version <= WAIT_COVERS.1 {
        let Some(ceiling_us) = ceiling(version) else {
            panic!("each version in `WAIT_COVERS` has a row in `WAIT_CEILINGS`");
        };
        assert!(
            GENERATION_WAIT_US * (1_000_000 - CLOCK_RATE_PPM)
                > ceiling_us * (1_000_000 + CLOCK_RATE_PPM),
            "`GENERATION_WAIT_US` on the fastest clock outlasts the ceiling of each version in `WAIT_COVERS` on \
             the slowest clock"
        );
        version += 1;
    }
};

const _: () = assert!(
    WAIT_COVERS.0 <= WAIT_VERSION && WAIT_VERSION <= WAIT_COVERS.1,
    "`WAIT_COVERS` holds `WAIT_VERSION`"
);

const _: () = assert!(
    matches!(ceiling(WAIT_VERSION), Some(bound) if WINDOW_MAX_US <= bound),
    "`WINDOW_MAX_US` stays within the row of `WAIT_VERSION` in `WAIT_CEILINGS`: a higher ceiling takes a new version"
);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Statement {
    Limits,
    SingleReach,
    Both,
    Neither,
}

impl Statement {
    pub(crate) fn of(limits: bool, single_reach: bool) -> Self {
        match (limits, single_reach) {
            (true, false) => Self::Limits,
            (false, true) => Self::SingleReach,
            (true, true) => Self::Both,
            (false, false) => Self::Neither,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Start {
    Driver(Driver),
    Attach(SpdkAttachError),
}

pub trait Device {
    fn built(&self) -> Statement;

    fn admit(&mut self, own: Pair, reach: Reach) -> Result<(), Start>;

    fn start(&mut self, reach: Reach) -> Result<(), Start>;

    fn ready(&mut self, own: Pair) -> Result<(Statement, Option<Reach>), Failed>;

    fn mint(&self, session: &Session, own: Pair, reach: Reach) -> Option<Fenced>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SingleReachCheck {
    Records(StoreError),
    Deposed,
    Reach(Reach),
    PastLimit(PastLimit),
    Window(u64),
    Fresh,
    Restart,
    Volume(Trigger),
    AttachPending,
    Exhausted(SessionRefusal),
    SuffixOnly,
    Origin,
    Local(Local),
    Persist(AdmissionError),
    EnrollRefused(Enrollment),
    EnrollWrite(StoreError),
    Driver(Driver),
    Attach(SpdkAttachError),
    Ready(Failed),
    Statement(Statement),
    Mapped(Reach),
    Bump(StoreError),
    Mint,
    Confirm(StoreError),
    /// The fresh sequence failed to reread the shard record during confirmation.
    Reread(StoreError),
    Unsupplied,
    Superseded,
    Named,
    Coverage(FenceRefused),
    Unconfirmed,
    Hold(AdmissionError),
    Release(AdmissionError),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub check: SingleReachCheck,
    pub recovery: Option<Target>,
}

impl From<Start> for SingleReachCheck {
    fn from(start: Start) -> Self {
        match start {
            Start::Driver(driver) => Self::Driver(driver),
            Start::Attach(error) => Self::Attach(error),
        }
    }
}

pub fn execution(observable: &[u8]) -> Execution {
    let bytes = <[u8; EXECUTION]>::try_from(observable).unwrap_or_else(|_| {
        let mut prefix = [0; EXECUTION];
        prefix.copy_from_slice(&Sha256::digest(observable)[..EXECUTION]);
        prefix
    });
    Execution::new(bytes)
}

/// The restart passes the host-local `record` it validated at its local-record step.
pub trait HoldSource: LocalSource {
    /// `held` returns `true` while an entry stands under the hold's name for `record`'s binding and key incarnation,
    /// whatever the entry's bytes, and `false` when that name is absent.
    ///
    /// # Errors
    ///
    /// `held` returns [`Local::Unreadable`] when it cannot read that name.
    fn held(&self, record: &LocalRecord) -> Result<bool, Local>;

    /// `release_held` durably removes the entry that [`HoldSource::held`] reads for `record`; an absent entry counts
    /// as removed.
    ///
    /// # Errors
    ///
    /// `release_held` returns [`AdmissionError::DurableWrite`] when the removal or its directory sync fails.
    fn release_held(&self, record: &LocalRecord) -> Result<(), AdmissionError>;
}

/// The fresh sequence passes the `record` that `persist` returned.
pub trait HoldRecords: LocalRecords {
    /// Durably records the single-reach hold for `record`'s attachment until one of its tenures confirms a shard
    /// record with empty checkpoint and ancestry fields. The single-reach fresh sequence calls `hold` after `persist`
    /// succeeds and before it bumps `E`. A failed hold write leaves the local record in place. The hold is the entry
    /// under the hold's name for `record`'s binding and key incarnation.
    ///
    /// # Errors
    ///
    /// `hold` returns [`AdmissionError::DurableWrite`] when the write fails.
    fn hold(&mut self, record: &LocalRecord) -> Result<(), AdmissionError>;

    /// `release_hold` durably removes the entry that [`HoldRecords::hold`] recorded for `record`; an absent entry
    /// counts as removed.
    ///
    /// # Errors
    ///
    /// `release_hold` returns [`AdmissionError::DurableWrite`] when the removal or its directory sync fails.
    fn release_hold(&mut self, record: &LocalRecord) -> Result<(), AdmissionError>;
}

#[derive(Debug, Clone, Copy)]
pub struct Restart<'a> {
    pub shard: Shard,
    pub holder: Holder,
    pub reach: Reach,
    pub execution: Execution,
    pub peers: &'a [Peer],
    pub bounds: Bounds,
    pub intervals: usize,
}

impl Restart<'_> {
    /// The compiler reports E0624 when another crate calls `Restart::run`:
    ///
    /// ```compile_fail,E0624
    /// use kestrike::failover::restart::LocalSource;
    /// use kestrike::failover::single_reach::{Device, HoldSource, Restart};
    /// use kestrike::storage::store::{Client, Store, WatermarkLog};
    ///
    /// fn run<S: Store, L: WatermarkLog>(
    ///     restart: &Restart<'_>,
    ///     client: &mut Client<S, L>,
    ///     local: &(impl LocalSource + HoldSource),
    ///     device: &mut impl Device,
    /// ) {
    ///     let _ = restart.run(client, local, device);
    /// }
    /// ```
    pub(crate) fn run<S: Store, L: WatermarkLog>(
        &self,
        client: &mut Client<S, L>,
        local: &impl HoldSource,
        device: &mut impl Device,
    ) -> Result<(Acquired<Restarted>, Enrolled), Refused> {
        let (shard, volume) = records(client, self.shard, &self.holder, self.reach, &self.bounds)?;
        let (record, volume) = (*shard.value(), volume.into_value());
        let read = Target::of(&record);
        let refuse = |check| Refused {
            check,
            recovery: Some(read),
        };
        if record.attempts == 0 {
            return Err(refuse(SingleReachCheck::Fresh));
        }
        judge(&self.holder, self.peers, &record, &volume).map_err(refuse)?;
        if record.checkpoint.is_none() && !record.ancestry.as_slice().is_empty() {
            return Err(refuse(SingleReachCheck::SuffixOnly));
        }
        if !possible(&record, &volume.layout) {
            return Err(refuse(SingleReachCheck::Named));
        }
        page_cap(&record).map_err(refuse)?;
        let unbound = |local| refuse(SingleReachCheck::Local(local));
        let stored = restart::bound_record(&self.holder, local, &volume).map_err(unbound)?;
        let own = stored.pair();
        let held = local.held(&stored).map_err(unbound)?;
        if held && unconfirmed(&record) {
            return Err(refuse(SingleReachCheck::Unconfirmed));
        }
        connect(device, own, record.reach).map_err(refuse)?;
        let binding = binding(&self.holder, self.execution);
        let (session, committed) = bump(client, &shard, binding, read)?;
        let target = session.target();
        let bumped = |check| Refused {
            check,
            recovery: Some(target),
        };
        if held {
            if committed_names(committed.read().value()) {
                return Err(bumped(SingleReachCheck::Unconfirmed));
            }
            local
                .release_held(&stored)
                .map_err(|error| bumped(SingleReachCheck::Release(error)))?;
        }
        let fenced = device
            .mint(&session, own, record.reach)
            .ok_or(bumped(SingleReachCheck::Mint))?;
        let attach = volume.pinned_attach(self.holder.host, own);
        let restarted = Restarted::complete(
            client,
            (committed.read(), &volume),
            (session, fenced, volume.recorded_pairs(), attach),
            self.intervals,
        )
        .map_err(|refused| bumped(SingleReachCheck::Coverage(refused)))?;
        Ok((Acquired::new(restarted), committed))
    }
}

fn unconfirmed(record: &ShardRecord) -> bool {
    #[cfg(test)]
    if tests::planted(tests::Plant::IgnoresHold)
        || tests::planted(tests::Plant::IgnoresHoldAndCommittedCheck)
    {
        return false;
    }
    record.checkpoint.is_some()
}

fn committed_names(committed: &ShardRecord) -> bool {
    #[cfg(test)]
    if tests::planted(tests::Plant::IgnoresHoldAndCommittedCheck) {
        return false;
    }
    !names_nothing(committed)
}

fn hold(local: &mut impl HoldRecords, persisted: &LocalRecord) -> Result<(), SingleReachCheck> {
    #[cfg(test)]
    if tests::planted(tests::Plant::SkipsHold) {
        return Ok(());
    }
    local.hold(persisted).map_err(SingleReachCheck::Hold)
}

fn names_nothing(record: &ShardRecord) -> bool {
    record.checkpoint.is_none() && record.ancestry.as_slice().is_empty()
}

fn binding(holder: &Holder, execution: Execution) -> TenureBinding {
    TenureBinding {
        instance: holder.instance,
        execution,
    }
}

/// The layout's grounds (`restart::layout_holds`), then the grounds on the capture and the session.
fn possible(record: &ShardRecord, layout: &Layout) -> bool {
    restart::layout_holds(record, layout) && captured(record)
}

fn captured(record: &ShardRecord) -> bool {
    record.checkpoint.is_none_or(|named| {
        let epoch = u64::from(named.session as u32);
        named.capture != 0
            && named.session >> 32 == record.generation.get()
            && epoch % 2 == 0
            && (2..=2 * u64::from(record.attempts)).contains(&epoch)
    })
}

/// # Errors
///
/// `admits` returns `Reserved` before checkpoint validation when `reservation` is `Some`.
pub(crate) fn admits(
    record: &ShardRecord,
    bounds: &Bounds,
    reservation: Option<ReservationLimits>,
) -> Result<(), StartRefusal> {
    if let Some(driver) = reservation {
        return Err(StartRefusal::Reserved { driver });
    }
    windowed(bounds).map_err(StartRefusal::Window)?;
    match captured(record) {
        true => Ok(()),
        false => Err(StartRefusal::Named),
    }
}

fn windowed(bounds: &Bounds) -> Result<(), u64> {
    let window = bounds.window();
    match window > WINDOW_MAX_US {
        true => Err(window),
        false => Ok(()),
    }
}

/// A page-cap refusal stops the record step before the bump.
fn page_cap(record: &ShardRecord) -> Result<(), SingleReachCheck> {
    Fencing::page_bytes(record)
        .map(drop)
        .map_err(|refusal| SingleReachCheck::Coverage(FenceRefused::Fencing(refusal)))
}

/// An entry that binds no instance passes, as in the restart's enrollment check.
pub(super) fn other_instance(holder: &Holder, volume: &VolumeRecord) -> bool {
    volume
        .live(holder.host)
        .and_then(|live| volume.event(live))
        .and_then(|entry| entry.instance)
        .is_some_and(|bound| bound != holder.instance)
}

fn records<S: Store, L: WatermarkLog>(
    client: &mut Client<S, L>,
    shard: Shard,
    holder: &Holder,
    reach: Reach,
    bounds: &Bounds,
) -> Result<(Read<ShardRecord>, Read<VolumeRecord>), Refused> {
    let refuse = |check| Refused {
        check,
        recovery: None,
    };
    let unread = |error| refuse(SingleReachCheck::Records(error));
    let volume = client
        .read::<VolumeRecord>(Key::Volume(holder.volume))
        .map_err(unread)?;
    let shard = client
        .read::<ShardRecord>(Key::Shard(shard))
        .map_err(unread)?;
    let record = shard.value();
    if record.active != holder.volume || record.owner != holder.host {
        return Err(refuse(SingleReachCheck::Deposed));
    }
    if reach == Reach::Shared || record.reach != reach {
        return Err(refuse(SingleReachCheck::Reach(record.reach)));
    }
    if let Err(past) = record.within_limit() {
        return Err(refuse(SingleReachCheck::PastLimit(past)));
    }
    windowed(bounds).map_err(|window| refuse(SingleReachCheck::Window(window)))?;
    Ok((shard, volume))
}

fn judge(
    holder: &Holder,
    peers: &[Peer],
    shard: &ShardRecord,
    volume: &VolumeRecord,
) -> Result<(), SingleReachCheck> {
    match contradiction(Role::Active, Some(peers), None, holder, shard, volume) {
        None => {}
        Some(Contradiction::Retire(Trigger::Events)) if pending(shard, volume) => {
            return Err(SingleReachCheck::AttachPending);
        }
        Some(Contradiction::Retire(trigger)) => return Err(SingleReachCheck::Volume(trigger)),
        Some(Contradiction::Unnamed) => {
            return Err(SingleReachCheck::Volume(Trigger::VolumeState));
        }
        Some(Contradiction::Ended) => return Err(SingleReachCheck::Local(Local::Ended)),
    }
    exhausted(shard).map_err(SingleReachCheck::Exhausted)
}

/// A shard with zero attempts awaits the volume's first attach when `volume.next == 0` and `volume.events` is empty.
fn pending(shard: &ShardRecord, volume: &VolumeRecord) -> bool {
    shard.attempts == 0 && volume.next == 0 && volume.events.is_empty()
}

fn connect(device: &mut impl Device, own: Pair, reach: Reach) -> Result<(), SingleReachCheck> {
    let built = device.built();
    if built != Statement::SingleReach {
        return Err(SingleReachCheck::Statement(built));
    }
    device.start(reach).map_err(SingleReachCheck::from)?;
    let ready = device.ready(own);
    #[cfg(test)]
    let ready = match tests::planted(tests::Plant::AcceptsUnready) {
        true => ready.or(Ok((Statement::SingleReach, Some(reach)))),
        false => ready,
    };
    match ready.map_err(SingleReachCheck::Ready)? {
        (Statement::SingleReach, Some(mapped)) if mapped == reach => Ok(()),
        (Statement::SingleReach, Some(mapped)) => Err(SingleReachCheck::Mapped(mapped)),
        (Statement::SingleReach, None) => Err(SingleReachCheck::Statement(Statement::Neither)),
        (statement, _) => Err(SingleReachCheck::Statement(statement)),
    }
}

fn bump<S: Store, L: WatermarkLog>(
    client: &mut Client<S, L>,
    shard: &Read<ShardRecord>,
    binding: TenureBinding,
    read: Target,
) -> Result<(Session, Enrolled), Refused> {
    #[cfg(test)]
    if tests::planted(tests::Plant::MintWithoutBump) {
        let session = crate::storage::session_at(read.generation.get(), read.attempts);
        return Ok((session, Enrolled::planted(shard.clone())));
    }
    let bumped = client.bump_bound(shard, binding).map_err(|error| Refused {
        recovery: Some(bump_target(&error, read)),
        check: SingleReachCheck::Bump(error),
    })?;
    let committed = bumped.enrolled();
    let session = Session::activate(bumped)
        .expect("the record step refused an exhausted generation or attempt counter");
    Ok((session, committed))
}

#[derive(Debug, Clone, Copy)]
pub struct Fresh {
    pub shard: Shard,
    pub holder: Holder,
    pub reach: Reach,
    pub execution: Execution,
    pub bounds: Bounds,
    pub intervals: usize,
}

impl Fresh {
    pub(crate) fn run<S: Store, L: WatermarkLog>(
        &self,
        client: &mut Client<S, L>,
        local: &mut impl HoldRecords,
        device: &mut impl Device,
    ) -> Result<(Acquired<Activated>, Enrolled), Refused> {
        let (shard, volume) = records(client, self.shard, &self.holder, self.reach, &self.bounds)?;
        let record = *shard.value();
        let read = Target::of(&record);
        let refuse = |check| Refused {
            check,
            recovery: Some(read),
        };
        if record.attempts > 0 {
            return Err(refuse(SingleReachCheck::Restart));
        }
        judge(&self.holder, &[], &record, volume.value()).map_err(refuse)?;
        let held = volume.value();
        if held.source != CreationSource::Provisioned || held.lineage != Lineage::None {
            return Err(refuse(SingleReachCheck::Origin));
        }
        if record.checkpoint.is_some() {
            return Err(refuse(SingleReachCheck::Named));
        }
        let host = self.holder.host;
        if other_instance(&self.holder, held) {
            return Err(refuse(SingleReachCheck::Local(Local::Binding)));
        }
        let Some(key) = held.enrollment_key(host) else {
            let refusal = match held.live(host) {
                Some(_) => Enrollment::Key,
                None => Enrollment::Unattached,
            };
            return Err(refuse(SingleReachCheck::EnrollRefused(refusal)));
        };
        page_cap(&record).map_err(refuse)?;
        let persisted = local
            .persist(&self.holder, read.attempts, key)
            .map_err(|error| refuse(SingleReachCheck::Persist(error)))?;
        if !self.holder.binds(persisted.binding()) {
            return Err(refuse(SingleReachCheck::Local(Local::Binding)));
        }
        #[cfg(test)]
        if tests::planted(tests::Plant::RetainsMarker) {
            let _ = local.retain_refusal(&persisted);
        }
        hold(local, &persisted).map_err(refuse)?;
        let own = persisted.pair();
        let enrolled = match held.enroll(host, own, &self.bounds) {
            Ok(Some(next)) => client
                .replace(&volume, next)
                .map_err(|error| refuse(SingleReachCheck::EnrollWrite(error)))?,
            Ok(None) => volume,
            Err(refusal) => return Err(refuse(SingleReachCheck::EnrollRefused(refusal))),
        };
        self.acquire(client, (local, &persisted), device, (&shard, &enrolled))
    }

    fn acquire<S: Store, L: WatermarkLog>(
        &self,
        client: &mut Client<S, L>,
        (local, persisted): (&mut impl HoldRecords, &LocalRecord),
        device: &mut impl Device,
        (shard, enrolled): (&Read<ShardRecord>, &Read<VolumeRecord>),
    ) -> Result<(Acquired<Activated>, Enrolled), Refused> {
        let own = persisted.pair();
        let read = Target::of(shard.value());
        let built = device.built();
        if built != Statement::SingleReach {
            return Err(Refused {
                check: SingleReachCheck::Statement(built),
                recovery: Some(read),
            });
        }
        let admitted = device.admit(own, shard.value().reach);
        admitted.map_err(|start| Refused {
            check: start.into(),
            recovery: Some(read),
        })?;
        #[cfg(test)]
        if tests::planted(tests::Plant::ConnectBeforeBump) {
            let _ = connect(device, own, shard.value().reach);
        }
        let binding = binding(&self.holder, self.execution);
        let (session, committed) = bump(client, shard, binding, read)?;
        let own_target = session.target();
        let refuse = |check| Refused {
            check,
            recovery: Some(own_target),
        };
        connect(device, own, shard.value().reach).map_err(refuse)?;
        let fenced = device
            .mint(&session, own, shard.value().reach)
            .ok_or(refuse(SingleReachCheck::Mint))?;
        let confirmed = self
            .confirm(client, own_target, committed.read())
            .map_err(refuse)?;
        if !names_nothing(confirmed.read().value()) {
            return Err(refuse(SingleReachCheck::SuffixOnly));
        }
        local
            .release_hold(persisted)
            .map_err(|error| refuse(SingleReachCheck::Release(error)))?;
        let fencing = Fencing::fenced(
            client,
            confirmed.read().value(),
            &session,
            self.intervals,
            FENCE_ROUNDS,
        )
        .map_err(|refused| refuse(SingleReachCheck::Coverage(refused)))?;
        let volume = enrolled.value();
        let activated = Activated {
            session,
            fenced,
            fencing,
            recorded: volume.recorded_pairs(),
            ended: volume.ended_attach_pairs().copied().collect(),
            attach: volume.pinned_attach(self.holder.host, own),
            layout: volume.layout,
        };
        Ok((Acquired::new(activated), confirmed))
    }

    /// Confirms the bumped record by an exact-version write of its own value and returns the read that write
    /// acknowledged, enrolled.
    fn confirm<S: Store, L: WatermarkLog>(
        &self,
        client: &mut Client<S, L>,
        own: Target,
        bumped: &Read<ShardRecord>,
    ) -> Result<Enrolled, SingleReachCheck> {
        if bumped.value().checkpoint.is_none() {
            match client.confirm_shard(bumped) {
                Ok(enrolled) => return Ok(enrolled),
                Err(StoreError::Refused(Refusal::Condition)) => {}
                Err(error) => {
                    self.reread(client, own, bumped)?;
                    return Err(SingleReachCheck::Confirm(error));
                }
            }
        }
        let read = self.reread(client, own, bumped)?;
        match client.confirm_shard(&read) {
            Ok(enrolled) => Ok(enrolled),
            Err(error) => {
                self.reread(client, own, bumped)?;
                Err(SingleReachCheck::Confirm(error))
            }
        }
    }

    /// Reads the shard record again and judges it against the bumped record: a record that moved the tenure ends
    /// `Superseded`, one that names a checkpoint `Named` and one that names journal ancestry `SuffixOnly`. If the
    /// store read fails, `reread` returns `SingleReachCheck::Reread` with the store error.
    fn reread<S: Store, L: WatermarkLog>(
        &self,
        client: &mut Client<S, L>,
        own: Target,
        bumped: &Read<ShardRecord>,
    ) -> Result<Read<ShardRecord>, SingleReachCheck> {
        let read = client
            .read::<ShardRecord>(Key::Shard(self.shard))
            .map_err(SingleReachCheck::Reread)?;
        let record = *read.value();
        if Target::of(&record) != own || record.active != self.holder.volume {
            return Err(SingleReachCheck::Superseded);
        }
        if record.checkpoint.is_some() {
            return Err(SingleReachCheck::Named);
        }
        match record.succeeds(bumped.value()) {
            Ok(()) => {}
            Err(SuccessorRule::Tenure) => return Err(SingleReachCheck::Superseded),
            Err(SuccessorRule::Ancestry) if !record.ancestry.as_slice().is_empty() => {
                return Err(SingleReachCheck::SuffixOnly);
            }
            Err(rule) => return Err(SingleReachCheck::Reread(StoreError::Successor(rule))),
        }
        if !record.ancestry.as_slice().is_empty() {
            return Err(SingleReachCheck::SuffixOnly);
        }
        Ok(read)
    }
}

#[cfg(test)]
#[path = "single_reach_tests.rs"]
pub(crate) mod tests;
