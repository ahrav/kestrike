//! [`role`] reads the volume record before the shard record (READ-ORDER) to classify this host's role for its
//! volume. It issues at most two store reads and no store write, touches no device and mints no session
//! (ROLE-LICENSES-NOTHING); its shard read may persist a raised watermark to the client's local log.
//! [`recover`] then runs the sequence of a restart or fresh role once, through a [`Fencer`], and returns the
//! [`Tenure`] the sequence acquired, or one [`Exit`] with the fencer's driver or table: the exit a refusal maps to,
//! or a hold when the sequence succeeded and the fencer still held a command.
//! [`stand_by`] holds a standby or unnamed host through its wait, publishes the wait's status to the host agent,
//! enrolls an attached host's pair and runs the takeover a nomination starts.
//!
//! Invariants:
//!
//! - NoEpochReuse: the serving authority comes only from the sequence's own result, whose session is its own
//!   acknowledged bump. A refusal builds no authority, and the next incarnation runs its sequence from step 1. A
//!   [`Tenure`]'s fields are private to the host composition, so only [`recover`] and [`stand_by`] build one, and
//!   only the crate-visible first step of [`bring_up`](super::serve::bring_up), `start_up`, takes it apart to
//!   serve; the incarnation's driver takes the driver alone out of a standby's tenure that it ends unwound ahead
//!   of its bring-up, and the authority and the fencing drop there.
//! - RecordsBeforeDevice: `recover` issues no device command of its own; the fencer connects at the sequence's first
//!   device step.
//! - HOST-LOSS-KEEPS-VOLUME: an exit requests a flip only where the sequence's refusal requested it.
//! - STATUS-FOLLOWS-SEQUENCE: [`recover`] and [`stand_by`] mark the volume's [`RecoveryStatus`] themselves, so the
//!   kind a report states is the sequence that ran and no caller's label. Each run of a sequence starts one attempt
//!   of that sequence's kind: `restart` or `fresh` by the role [`recover`] was given, `takeover` for a nomination
//!   [`stand_by`] accepted. A refusal ends the attempt with its class. The attempt reads completed only once the
//!   sequence's tenure is built, and `lineage` only when that tenure's restart went through its lineage arm or the
//!   refusal names the arm's own hold. A role or a view period that runs no sequence marks nothing, and so does an
//!   end with neither a refusal nor a tenure: a sequence that unwound, and one that succeeded while its fencer kept
//!   a command or beside a lent closure whose drop unwound, leave the attempt running. The status confers nothing:
//!   no sequence, exit or authority reads it
//!   (`ReportsConferNoAuthority`). [`stand_by`] also keeps the stage of its shard write-back on the status
//!   (`RecoveryStatus::barrier`).
//! - NAMED-STANDBY, DETECTION-CARRIES-NO-SAFETY: the takeover's own step 1 and compare-and-swap decide each takeover
//!   [`stand_by`] starts.
//! - ENROLL-BEFORE-REGISTER: [`stand_by`] makes an attached unnamed host's local record durable before its one
//!   enrollment write. Its wait and its enrollment issue no Register; a standby's pair is registered at the
//!   device only by its takeover, at the takeover's own step, when the first Report lists none.
//!   A named standby makes its local record durable before writing the pair enrollment for its live attach.
//! - EARLY-END: three ends of an incarnation ahead of serving hand the host a final status with the report entry of
//!   what the incarnation observed: a fresh first acquisition's refusal that asks no retirement and reruns
//!   (`fresh_rerun_status`, which `incarnation::begin` hands over), a setup fault of a bring-up
//!   (`setup_fault_status`, which [`bring_up`](super::serve::bring_up) hands over) and a bring-up that holds short
//!   of `Live` over a root of an unsupported version (`unsupported_status`, which `serve::ended_short` hands
//!   over). Such a status names no tenure, and its entry names none and holds the role `Owner` beside the fields its
//!   end observed (NO-INVENTED-VALUES). Its phase is never `Held`, which a reader of the report takes for a device
//!   hold and classes blocked, and never `Parked`, which states a process that still runs ([`Status::parked`]). What
//!   the agent seals of it and credits for it is the agent's rule (`Agent::seal` in [`agent`](super::agent)),
//!   and the label it keeps where the custody's release unwinds behind its hand-over is stated with
//!   `Announce::ended` in `incarnation`.
//!   When the volume guard holds back the first format before `Live`, `serve::ended_short` hands over an
//!   EARLY-END status that `held_back_status` builds.
//! - REQUEST-PARK: two ends of an incarnation ahead of serving park on a status that carries the report entry of
//!   their request to retire: a fresh first acquisition's refusal that asks to retire (`fresh_request_status`,
//!   which `incarnation::begin` builds for a role read of `Role::Fresh` and for a restart role's resumed first
//!   acquisition) and a bring-up that ends short of `Live` with the request
//!   (`short_request_status`, which `serve::ended_short` builds from the owner in its custody). The status names
//!   no tenure and carries the request's `(g, owner, E)` as its target, which a holder of the status reads and no
//!   report carries. Its entry holds the role `Owner` beside the fields its end observed (NO-INVENTED-VALUES),
//!   under the phase `Parked`, which states a process that still runs, and the label `retire`. A fresh
//!   acquisition acquired no tenure and built no serving authority, so its entry names neither and holds no flip
//!   flag; a bring-up's entry names the tenure its own sequence acquired. The entry's recovery part is dated at
//!   one reading of the turn clock, as the status is built, and the park publishes that status as it stands
//!   (ONE-EXIT in `incarnation`), so the part's age stays at that reading for as long as the park lasts. What
//!   the agent seals of the status and counts for it is the agent's rule for a parked status, which this end
//!   leaves as it is: a report carries the entry only while the agent's last receipt of the status is within
//!   `STALE_US`, no later status of the volume has replaced it and the entry fits under the report's cap of 128
//!   entries, and the agent counts a sealed entry as the owned role's, since the process still runs. A report
//!   without the entry does not show that the park ended. A first bump whose reply is unknown is settled by the
//!   acquisition itself (`Fresh::settle` in `failover::fresh`), and it refuses `fresh::Check::Bump` with the store
//!   class `unknown`, the refusal such a request parks on, only where that settlement ends unknown: a read of it
//!   finds another tenure than attempt 1 of its own, a first acquisition's checks refuse, its rounds or its span
//!   run out, or the store client withdrew. A bump that committed behind its lost reply leaves the record at
//!   `E = 1`, where the settlement sends no bump: a round of it that reads that record ends the acquisition with no
//!   request (`fresh::Check::Restart`), and where no round reads it the request parks in the fresh role over a
//!   record at `E = 1`. Where the park's
//!   first role read
//!   returns the restart role, its wait ends for a changed role ahead of the first period, behind one offer of
//!   the status, so the entry may reach no report; the incarnation's end reports `Rerun::RoleChanged` for a run
//!   announced settled and `Rerun::RoleUnsettled` otherwise (`Settling::changed`), and the next run surveys anew.
//!   The commit alone does not give that read: a first read that fails on a usable client keeps the park, and so
//!   does a volume record that names another shard, which reads as the retired role and leaves the request's
//!   status as it stands. What the park does at that read is one rule, and whether the request is admitted is
//!   another (`Retirement::admit`). The commit wrote `E = 1`: the request of the plain refusal of that bump
//!   (`fresh::Check::Bump`) is admitted there, on the same shard, generation, owner and active volume, and the
//!   request of that refusal inside `fresh::Check::Retention`, which names its exact target, is stale there. The
//!   status confers nothing, as every report entry (`ReportsConferNoAuthority`). The request to retire of a
//!   restart's own sequence parks on no such status: its incarnation hands the request to its caller
//!   (RETIRE-HANDED in `incarnation`).

use super::agent::STALE_US;
use super::cause::Cause;
use super::duties::STATUS_US;
use super::exit::{Exit, Refusal, Rerun};
use super::fencer::{Connect, Fencer, Release};
use super::gate::HostGate;
use super::incarnation::UNVETTED;
use super::inputs::{self, Inputs};
use super::link::{Run, Status, StatusCell};
use super::time_namespace;
use std::cell::{Cell, RefCell};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::atomic::{AtomicBool, Ordering};

use super::serve::{Surveyed, wait_with};
use crate::failover::admission::AdmissionError;
use crate::failover::attachments::{ControlPlane, InstanceId, Peer};
use crate::failover::detect::host::Revalidated;
use crate::failover::flip::{VolumeMismatch, volume_state};
use crate::failover::fresh::{self, Refusals};
use crate::failover::identity::Key as ReservationKey;
use crate::failover::poll::Holder;
use crate::failover::reconcile::{Enrolling, StandbyGate, enroll_standby, records_admit_standby};
use crate::failover::record::LocalRecord;
use crate::failover::records::Host;
use crate::failover::records::{
    Execution, Label, LabelState, Reach, ShardRecord, StatedLimits, VolumeId, VolumeRecord,
    VolumeState,
};
use crate::failover::report::{
    Barrier, Ended as Exited, HeldShape, Metadata, Phase, RecordedRole, Recovery as RecoveryPart,
    RecoveryCheck, RecoveryKind, RecoveryNext, RecoveryOutcome, RecoveryRefusal, RecoveryStatus,
    RefusedLoad, StoreOutcomes, VolumeEntry, Withdrawal, held_tenure,
};
use crate::failover::restart::{self, Check, Local, LocalSource};
use crate::failover::retire::Target;
use crate::failover::serving::State;
use crate::failover::single_reach;
use crate::failover::takeover::{Attachments, Next, listed_within};
use crate::net::ownership::{ActivatedEpoch, Shard, ShardGeneration};
use crate::storage::Labeled;
use crate::storage::page_coverage::{FenceRefused, Fencing, FencingRefusal, Withdraw};
use crate::storage::store::{
    Client, Enrolled, Key, Read, Refusal as Unwritten, Store, StoreError, Watch, WatermarkLog,
};
use crate::storage::{
    BufferArena, Disk, MetadataOutcome, OpenReason, Platform, Readiness, ServingAuthority,
    ServingClock, Session, contain,
};

/// What the records say this host is for its volume. A role selects a sequence and licenses no write, device
/// command or session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// The shard record names this host owner of this active volume at `E > 0`: a host that served the volume, a
    /// planned handoff's target and a successor whose takeover write committed each run the same-host restart.
    Restart,
    /// The shard record names this host owner of this active volume at `E = 0`.
    Fresh,
    /// `target` is the record's `(g, owner, E)`, which a nomination must name for the takeover to start.
    Standby { target: Target },
    /// Every other case on a volume that is neither retired nor deleted: the host of a spare that no flip made
    /// active, an attached host the record names in no role, and a former owner whose volume read came before the
    /// displacing flip marked that volume active.
    Unnamed,
    /// The volume is retired: its record shows retired or deleted, or shows active while the shard record names
    /// another active volume (`flip::volume_state`). This takes precedence over the shard record's host assignments.
    /// A volume whose record names another shard than the shard record's reads `Retired` as well: it is that shard's
    /// volume, and this host issues it no command (HOLD-UNDER-NAMED-SHARD in `failover::flip`).
    Retired,
}

/// The result of a single-reach sequence, which [`recover`] alone turns into a serving authority, in the tenure that
/// holds the driver the sequence's fencer released. The field is private to this module, so a caller reads the
/// result and builds no authority from it:
///
/// ```compile_fail,E0308
/// # use kestrike::failover::bounds::Bounds;
/// # use kestrike::failover::restart::Restarted;
/// # use kestrike::host::Acquired;
/// # use kestrike::storage::{ServingAuthority, ServingClock};
/// fn authority(acquired: Acquired<Restarted>, bounds: Bounds, clock: Box<dyn ServingClock>) {
///     let _ = ServingAuthority::restarted(bounds, clock, acquired);
/// }
/// ```
///
/// ```compile_fail,E0616
/// # use kestrike::failover::fresh::Activated;
/// # use kestrike::host::Acquired;
/// fn result(acquired: Acquired<Activated>) -> Activated {
///     acquired.0
/// }
/// ```
#[derive(Debug)]
pub struct Acquired<T>(T);

impl<T> Acquired<T> {
    pub(crate) fn new(result: T) -> Self {
        Self(result)
    }
}

impl<T> std::ops::Deref for Acquired<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reached(Option<(Reach, Execution)>);

impl Reached {
    pub fn of(record: &ShardRecord, execution: Execution) -> Self {
        match record.reach {
            Reach::Shared => Self(None),
            reach => Self(Some((reach, execution))),
        }
    }

    /// The selector of a test whose store holds no decodable shard record: the reservation sequences, whose own
    /// first read reports the store's state.
    #[cfg(test)]
    pub(crate) fn unread() -> Self {
        Self(None)
    }

    fn single(self) -> Option<(Reach, Execution)> {
        self.0
    }
}

/// Reads the volume record once, then the shard record once.
///
/// # Errors
///
/// [`role`] returns the first read error, after at most one request when the volume read fails. The shard read
/// requires a successful volume read. `StoreError::Log`, `Regression` and `Namespace` withdraw the client.
pub fn role<S: Store, L: WatermarkLog>(
    client: &mut Client<S, L>,
    shard: Shard,
    holder: &Holder,
) -> Result<Role, StoreError> {
    survey(client, shard, holder).map(|(role, _, _)| role)
}

/// [`role`] with the two records its reads returned: the volume record, which a waiting host judges its attach and
/// peers by, and the shard record, which with the volume record decides whether an unnamed host calls its
/// enrollment. The volume read goes through the client's volume memo ([`Client::read_volume`]), so a wait's reads of
/// an unchanged record decode it once.
///
/// # Errors
///
/// As for [`role`].
pub fn survey<S: Store, L: WatermarkLog>(
    client: &mut Client<S, L>,
    shard: Shard,
    holder: &Holder,
) -> Result<(Role, VolumeRecord, ShardRecord), StoreError> {
    let volume = client.read_volume(holder.volume)?;
    let record = client.read::<ShardRecord>(Key::Shard(shard))?;
    let role = classify(holder, record.value(), volume.value());
    Ok((role, volume.into_value(), record.into_value()))
}

/// A retired volume, by [`volume_state`], takes precedence over the shard record's host assignments, and so does a
/// volume whose record names another shard.
fn classify(holder: &Holder, shard: &ShardRecord, volume: &VolumeRecord) -> Role {
    match volume_state(shard, volume) {
        Ok(VolumeState::Active) => {}
        Ok(VolumeState::Provisioning | VolumeState::Fresh) => return Role::Unnamed,
        Ok(VolumeState::Retired | VolumeState::Deleted)
        | Err(
            VolumeMismatch::ActiveElsewhere
            | VolumeMismatch::RetiredNamedActive
            | VolumeMismatch::ForeignShard,
        ) => {
            return Role::Retired;
        }
    }
    if shard.owner == holder.host {
        return if shard.attempts > 0 {
            Role::Restart
        } else {
            Role::Fresh
        };
    }
    if shard.standby == Some(holder.host) {
        return Role::Standby {
            target: Target::of(shard),
        };
    }
    Role::Unnamed
}

/// A tenure one sequence acquired: the serving authority built from the sequence's own result, the coverage fencing
/// that the owner installs, the driver the fencer released once each of its commands reached its terminal, and the
/// fencer's arena, the one whose memory that driver registered and the volume attaches over. The fields are private
/// to the host composition: only [`recover`] and a [`stand_by`] takeover build a tenure, and only `start_up`, the
/// crate-visible first step of [`bring_up`](super::serve::bring_up), takes it apart to serve. The fencing reaches the owner's `install_coverage` with no hold or cover write after the sequence
/// returned, so a warm restart's load filters its restored entries against the coverage the live fencing holds.
///
/// A caller outside the host composition names a tenure:
///
/// ```
/// # use kestrike::host::Tenure;
/// # use kestrike::storage::Platform;
/// fn hand_over<P: Platform, D>(tenure: Tenure<'_, P, D>) -> Tenure<'_, P, D> {
///     tenure
/// }
/// ```
///
/// It can neither build one nor reach one of its parts:
///
/// ```compile_fail,E0451
/// # use kestrike::host::Tenure;
/// # use kestrike::storage::Platform;
/// fn swap<P: Platform, D>(tenure: Tenure<'_, P, D>, disk: D) -> Tenure<'_, P, D> {
///     Tenure { disk, ..tenure }
/// }
/// ```
///
/// ```compile_fail,E0616
/// # use kestrike::host::Tenure;
/// # use kestrike::storage::Platform;
/// fn driver<P: Platform, D>(tenure: Tenure<'_, P, D>) -> D {
///     tenure.disk
/// }
/// ```
///
/// ```compile_fail,E0616
/// # use kestrike::host::Tenure;
/// # use kestrike::storage::Platform;
/// fn fencing<P: Platform, D>(tenure: &mut Tenure<'_, P, D>) {
///     let _ = &mut tenure.fencing;
/// }
/// ```
///
/// ```compile_fail,E0616
/// # use kestrike::host::Tenure;
/// # use kestrike::storage::Platform;
/// fn authority<P: Platform, D>(tenure: &mut Tenure<'_, P, D>) {
///     let _ = &mut tenure.authority;
/// }
/// ```
pub struct Tenure<'a, P: Platform, D> {
    pub(super) authority: ServingAuthority,
    pub(super) fencing: Fencing,
    pub(super) disk: D,
    pub(super) arena: &'a BufferArena<P>,
    pub(super) lineage: bool,
    pub(super) enrolled: Option<Enrollment>,
    /// A restart or takeover sets `named` to its [`Restarted::read`]; a fresh acquisition sets `named` to `None`.
    ///
    /// [`Restarted::read`]: crate::failover::restart::Restarted::read
    pub(super) named: Option<Read<ShardRecord>>,
}

/// `Enrollment::read` carries the version committed by the acknowledged shard write.
#[derive(Debug, Clone)]
pub(crate) struct Enrollment(Enrolled);

impl Enrollment {
    pub(crate) fn of(enrolled: Enrolled) -> Self {
        Self(enrolled)
    }

    pub(crate) fn read(&self) -> &Read<ShardRecord> {
        self.0.read()
    }

    pub(crate) fn into_enrolled(self) -> Enrolled {
        self.0
    }

    #[cfg(test)]
    pub(crate) fn planted(read: Read<ShardRecord>) -> Self {
        Self(Enrolled::planted(read))
    }
}

impl<P: Platform, D> Tenure<'_, P, D> {
    /// Whether the restart reached its fencing boundary through its lineage arm ([`Restarted::lineage`]), which the
    /// volume's recovery status records as kind `lineage` (STATUS-FOLLOWS-SEQUENCE).
    ///
    /// [`Restarted::lineage`]: crate::failover::restart::Restarted::lineage
    pub fn lineage(&self) -> bool {
        self.lineage
    }

    #[cfg(test)]
    pub(crate) fn named(&self) -> Option<&Read<ShardRecord>> {
        self.named.as_ref()
    }

    /// The `(g, owner, E)` of the tenure's session, the value `serve::start_up` reads as it brings the tenure up.
    #[cfg(test)]
    pub(crate) fn target(&self) -> Target {
        self.authority.session().target()
    }

    /// The `(g, a)` of the tenure's session, which an owner over the tenure serves at.
    pub fn session(&self) -> (ShardGeneration, ActivatedEpoch) {
        let session = self.authority.session();
        (session.generation(), session.epoch())
    }

    /// Whether the tenure's sequence named a warm source for the attach: its restart or takeover read a shard
    /// record that names a checkpoint, the record the warm source derives from ([`Restarted::read`]). An owner that
    /// reaches `Live` over such a tenure opened warm; a fresh acquisition names none.
    ///
    /// [`Restarted::read`]: crate::failover::restart::Restarted::read
    pub fn opens_warm(&self) -> bool {
        let named = self.named.as_ref();
        named.is_some_and(|read| read.value().checkpoint.is_some())
    }

    /// The warm source the tenure's authority carries to the attach, which step 9 of the restart or takeover
    /// built from the record of its own sequence. The checkpoint it names is the one the tenure's load is given,
    /// a value that no write of the tenure's read reaches: [`incarnate`](super::incarnation::incarnate) reads it
    /// here, ahead of the bring-up, as the refused checkpoint it hands to its cold fallback.
    pub(crate) fn warm(&self) -> Option<&crate::storage::WarmSource> {
        self.authority.warm()
    }

    pub(crate) fn capturing(&mut self, until: Option<u64>) {
        self.authority.capturing(until);
    }
}

/// An incarnation that returned no usable [`Tenure`], and what its fencer released as [`Fencer::release`]
/// returned it: the driver, the table, [`Release::Unconnected`] where the connect never ran or unwound, or
/// [`Release::Refused`] where it ran and returned an attach error. The exit is the one a refusal maps to,
/// [`Exit::Retired`], [`Rerun::Unwound`] when the sequence unwound, a hold at the acquired tenure's `(g, owner, E)`
/// when the sequence succeeded, its bump committed, and the fencer still held a command, or [`Exit::Fault`] when a
/// waiting role was given a fencer that had connected. Where what the end left unused, the serving clock no
/// authority took, a closure the caller lent the fencer or the authority of a success whose fencer held a
/// command, unwound as it dropped, the exit is [`Rerun::Unwound`] in the place of any of these. A success whose
/// fencer released its driver beside a lent closure that unwound as it dropped ends here too, [`Rerun::Unwound`]
/// with that driver. The caller ends a returned driver or table through the proven stop.
pub struct Ended<'a, D: Disk> {
    pub exit: Exit,
    pub device: Release<'a, D>,
    /// The class of the sequence's own refusal that `exit` maps: the restart's, the fresh path's, or the standby
    /// takeover's whose next step reruns the incarnation. `None` for the exits no sequence refusal made: a retired
    /// role, an unwound sequence, a waiting role given a connected fencer, a failed role read, a changed role, a stop,
    /// the hold of a success whose fencer still held a command, and a success that a lent closure's drop ended.
    pub refusal: Option<RecoveryRefusal>,
    /// The typed cause of the refusal: the check of the sequence's own refusal, or the attach error the fencer kept
    /// where the connect returned one and the sequence's check does not name it: a restart or a takeover whose
    /// ready step refused behind an attach error that names no driver condition, and a fresh path whose host-ID
    /// step refused behind any attach error. An end with no refusal reads `None` here, except these. An end that
    /// the time namespace's check refused, ahead of every step, carries that refusal as
    /// [`Cause::TimeNamespace`]: its exit is [`Rerun::TimeNamespace`], or [`Rerun::Unwound`] where what it left
    /// unused unwound as it dropped. An end that `incarnation::begin` builds for a single-reach check ahead of
    /// its sequence, of the record's reach, of the mapped volume or of the fencer it could not build, carries
    /// that check as a [`Cause::Open`]. An end that had an exit, and whose unused clock, lent closure or
    /// authority unwound as it dropped, keeps the cause it carried, and where it carried none it keeps the exit
    /// it had ahead of that drop here, as [`Cause::Exit`]. A waiting role whose fencer held no device ends
    /// through no exit, so where its unused clock or its uncalled connector unwound it had no exit ahead of
    /// that drop and reads `None`; a waiting role that was given a connected fencer had its [`Exit::Fault`]
    /// ahead of the drop and keeps it here, as [`Cause::Exit`]. A success that such a closure ended
    /// carries its exit, [`Rerun::Unwound`], here.
    pub cause: Option<Cause>,
    /// Whether a fresh first acquisition's refusal shows the record bumped, which selects the restart's role for the
    /// park: the flip target the refusal carries is past `E = 0`, or, for a refusal that carries no target, its check
    /// is one that follows the acknowledged bump with the record as the bump wrote it (`fresh::Check::restarts`), as
    /// the fence's refusals that park are. A `fresh::Check::Restart` reads true as well: its record stood
    /// past `E = 0` when the attempt read it. A bump of unknown reply and
    /// every other refusal ahead of the bump read false, the page cap that the record checks refuse and the host
    /// parks among them, as does
    /// every end of another sequence. Behind an acknowledged bump the records name the host for a restart.
    /// For single reach, the fresh arm reads the refusal's recovery target. A pre-bump refusal can carry a target
    /// already past `E = 0`.
    pub bumped: bool,
}

/// What [`recover`] returns.
pub enum Recovery<'a, P: Platform, D: Disk> {
    Tenure(Box<Tenure<'a, P, D>>),
    Ended(Box<Ended<'a, D>>),
    /// [`Role::Standby`] and [`Role::Unnamed`] hold no tenure. The call returns this where the time namespace's
    /// check passed, the fencer it took held no device and nothing it dropped unwound: it ran no sequence, made
    /// no store request and read no host-local record. That fencer's release, which the call dropped, was
    /// [`Release::Unconnected`] where its connect had not run, or had unwound at an earlier start that its
    /// caller contained, and [`Release::Refused`] where its connect had already returned an attach error.
    Waits,
}

/// The store client, the host-local records and the control plane one recovery reads and writes through, with the
/// fresh path's refusal tally. The restart reads `local`; the fresh path persists it and checks `plane`'s listing.
pub struct Sources<'r, S: Store, L: WatermarkLog, R, K> {
    pub client: &'r mut Client<S, L>,
    pub local: &'r mut R,
    pub plane: &'r mut K,
    pub refusals: &'r mut Refusals,
}

/// The caller publishes the incarnation's `Starting` status before this call (STARTING-ORDER in [`super`]).
///
/// Runs the sequence `role` names, once: `Restart::run` for [`Role::Restart`] and `Fresh::run` for
/// [`Role::Fresh`], through `fencer`. The serving authority comes only from the sequence's success, through
/// [`ServingAuthority::restarted`] or [`ServingAuthority::activated`] on `clock`, and the tenure takes the driver
/// [`Fencer::release`] returns with the fencer's arena. A success whose fencer still holds a command ends
/// [`Exit::Held`] at the acquired tenure's `(g, owner, E)`: the sequence's bump advanced `E`, and `Ended::device`
/// carries the fencer's table for the proven stop. A refusal maps to one [`Exit`] by `restart_exit` or `fresh_exit`,
/// and the sequence issued no device command after it. A sequence that unwinds ends [`Rerun::Unwound`] with the
/// fencer's release, in builds whose panics unwind. An unwind ahead of the connect releases
/// [`Release::Unconnected`], and so does the connect closure's own unwind, which produced no driver and returned
/// no error. An unwind behind a connect that attached, one
/// inside the command table's build among them, leaves the driver or the table in the fencer, which releases it
/// for the caller's stop. A sequence that refuses or unwinds behind a connect that returned an attach error
/// releases [`Release::Refused`]: the connect closure retains any controller its partial
/// attach left attached, and the incarnation hands the caller's stop the custody that says so. [`Role::Retired`]
/// ends with [`Exit::Retired`]; [`Role::Standby`] and
/// [`Role::Unnamed`] return [`Recovery::Waits`] when the fencer holds no device, and end [`Exit::Fault`] with its
/// driver or table otherwise: their caller hands them a fencer whose connect has not run, and
/// `incarnation::begin` hands this function no waiting role: it ends one whose record's reach or whose device
/// parts it does not serve on a fault, with the connect uncalled, and runs every other one's wait through
/// [`stand_by`]. For a fencer whose connect had already returned an attach error, the call returns
/// [`Recovery::Waits`] and drops the [`Release::Refused`] it released where the time namespace's check passed;
/// where that check refused, the call ends ahead of the role's match, [`Rerun::TimeNamespace`] with the refusal
/// as its cause, and the end carries that [`Release::Refused`]. A role or refusal that reaches no device
/// step drops the connect closure uncalled.
/// `clock` goes into the authority of the sequence's tenure, taken inside the sequence's unwind boundary on its
/// success. An end whose sequence took no clock drops it inside an unwind boundary, behind the sequence's mapping
/// of its refusal and ahead of the fencer's release; the end of a fencer that had connected at entry, which a
/// waiting role and a single-reach sequence refuse, is one of them. One end releases first: a success that
/// takes no tenure, since its fencer kept a command or a closure the caller lent
/// unwound as it dropped, releases first and drops the clock inside the authority it discards, behind the end
/// that holds what the fencer released. Each
/// release takes the closures the caller lent the fencer out of it and drops each once, with no call of it,
/// inside a boundary of its own: a connector that was never called, and then the admission closure of a
/// single-reach fencer, whether or not the sequence called it (LENT-DROPS in [`super`]). A drop of any of the
/// three that unwinds changes the end's exit to [`Rerun::Unwound`] and keeps its refusal, its cause and its
/// device ([`Ended::cause`]); a waiting role where one unwinds ends [`Rerun::Unwound`] with what its fencer
/// released, [`Release::Unconnected`] for the fencer its caller hands it, and no cause in the place of
/// [`Recovery::Waits`]; and a success beside a closure
/// whose drop unwinds takes no tenure: it ends [`Rerun::Unwound`] with the driver its fencer released, for the
/// caller's stop, and what the sequence built drops inside an unwind boundary.
/// With a [`Reached`] of `Instance` or `Attached` reach, [`Role::Restart`] runs the single-reach restart sequence
/// and [`Role::Fresh`] the single-reach fresh sequence, and `single_exit` maps each refusal to one [`Exit`]. The
/// restart and fresh reservation sequences refuse shard records with `Instance` or `Attached` reach on their first
/// read.
///
/// `recovery` is the volume's recovery status, the caller's accumulator, which the call does not reset: a
/// caller that runs one incarnation a process gives [`RecoveryStatus::NO_ATTEMPT`], and one that keeps the
/// status across incarnations keeps it for its report writer's boot. `now_us` is
/// the time of this incarnation's start on the owner's turn clock. A restart or fresh role starts one
/// attempt of its kind at `now_us` before its sequence runs, and the call ends it as STATUS-FOLLOWS-SEQUENCE
/// states; every other role leaves `recovery` as it is.
pub fn recover<'a, P, D, C, S, L, R, K>(
    (_gate, time): (&HostGate, &time_namespace::Source<'_>),
    (role, reached): (Role, Reached),
    (inputs, peers): (&Inputs, &[Peer]),
    sources: Sources<'_, S, L, R, K>,
    mut fencer: Fencer<'a, P, D, C>,
    clock: Box<dyn ServingClock>,
    (recovery, now_us): (&mut RecoveryStatus, u64),
) -> Recovery<'a, P, D>
where
    P: Platform,
    D: Disk,
    C: Connect<D>,
    S: Store,
    L: WatermarkLog,
    R: single_reach::HoldSource + single_reach::HoldRecords,
    K: ControlPlane,
{
    if let Err(refused) = time_namespace::check(time) {
        let exit = Exit::Rerun(Rerun::TimeNamespace);
        let cause = Cause::TimeNamespace(refused);
        return Recovery::Ended(unsequenced(fencer, clock, exit, Some(cause)));
    }
    let Sources {
        client,
        local,
        plane,
        refusals,
    } = sources;
    if matches!(role, Role::Restart | Role::Fresh)
        && reached.single().is_some()
        && fencer.holds_device()
    {
        return Recovery::Ended(connected(fencer, clock, "a single-reach sequence"));
    }
    match role {
        Role::Restart => recovery.start(RecoveryKind::Restart, now_us),
        Role::Fresh => recovery.start(RecoveryKind::Fresh, now_us),
        Role::Retired | Role::Standby { .. } | Role::Unnamed => {}
    }
    let mut bumped = false;
    // The clock stays in this frame until a sequence's success takes it for its authority, inside the sequence's
    // unwind boundary. A sequence that refuses or unwinds leaves it here, for the guarded drop behind the record
    // of its end: its drop never runs ahead of the refusal's mapping, and no unwind of a sequence passes it.
    // WINDOW-WAIT: a shared-reach restart reads it behind its preempt, inside that same boundary.
    let clock = std::cell::RefCell::new(Some(clock));
    // One arm runs one sequence, whose success maps once: the clock stands for that take.
    let serving_clock = || {
        let clock = clock.borrow_mut().take();
        clock.expect("one sequence's success takes the serving clock once")
    };
    let reading = || clock.borrow().as_ref().and_then(|clock| clock.now_us());
    let sequence = match (role, reached.single()) {
        (Role::Restart, Some(single)) => contain(|| {
            inputs::single_restart(inputs, peers, single)
                .run(client, &*local, &mut fencer)
                .map(|(acquired, read)| {
                    let taken = serving(inputs, serving_clock(), acquired.0, None);
                    Taken {
                        authority: enrolled(taken.authority, read.read()).headed(inputs.head()),
                        enrolled: Some(Enrollment::of(read)),
                        ..taken
                    }
                })
                .map_err(|refused| single_cause(&refused, role))
        }),
        (Role::Fresh, Some(single)) => contain(|| {
            inputs::single_fresh(inputs, single)
                .run(client, local, &mut fencer)
                .map(|(acquired, read)| {
                    let (authority, fencing) =
                        ServingAuthority::activated(inputs.bounds(), serving_clock(), acquired.0);
                    Taken {
                        authority: enrolled(authority, read.read()).headed(inputs.head()),
                        fencing,
                        lineage: false,
                        enrolled: Some(Enrollment::of(read)),
                        named: None,
                    }
                })
                .map_err(|refused| {
                    bumped = refused.recovery.is_some_and(|flip| flip.attempts > 0);
                    single_cause(&refused, role)
                })
        }),
        (Role::Restart, None) => contain(|| {
            let mut timed = Timed::over(&mut fencer, &reading);
            let ran = inputs::restart(inputs, peers).run(client, &*local, &mut timed);
            let since = timed.since;
            let refused = match ran {
                Ok(restarted) => return Ok(serving(inputs, serving_clock(), restarted, since)),
                Err(refused) => refused,
            };
            let mut exit = restart_exit(&refused);
            let mut cause = Cause::Restart(refused.check.clone());
            if refused.check == Check::Unheld {
                let fresh = inputs::fresh(inputs);
                let (shard, volume) = (inputs.shard(), inputs.holder().volume);
                recovery.start(RecoveryKind::Fresh, now_us);
                match fresh.resume(client, plane, local, &mut fencer, refusals) {
                    Ok(result) => {
                        return result
                            .map(|activated| activated_by(inputs, serving_clock(), activated))
                            .map_err(|refused| fresh_end(&refused, shard, volume));
                    }
                    Err(hold) => {
                        recovery.unresumed();
                        if let Some(check) = hold.rerun() {
                            exit = fresh_class(&check, &check);
                            cause = Cause::Fresh(check);
                        }
                    }
                }
            }
            Err((exit, Some((RecoveryRefusal::from(&refused), cause))))
        }),
        (Role::Fresh, None) => contain(|| {
            inputs::fresh(inputs)
                .run(client, plane, local, &mut fencer, refusals)
                .map(|activated| activated_by(inputs, serving_clock(), activated))
                .map_err(|refused| {
                    // A refusal with no flip target takes the bump's state from its check: the fence's
                    // refusals that park follow the acknowledged bump and carry no target, and the page cap
                    // that the record checks refuse parks ahead of the bump.
                    let restarts = refused.check.restarts();
                    bumped = refused.flip.map_or(restarts, |flip| flip.attempts > 0);
                    fresh_end(&refused, inputs.shard(), inputs.holder().volume)
                })
        }),
        (Role::Retired, _) => Ok(Err((Exit::Retired, None))),
        (Role::Standby { .. } | Role::Unnamed, _) => {
            if fencer.holds_device() {
                return Recovery::Ended(connected(fencer, clock.into_inner(), "a waiting role"));
            }
            // A waiting role ends through no exit. Where the clock it never used or the connector that was
            // never called unwinds as it drops, that unwind is the role's end, with nothing connected. The
            // clock drops ahead of the fencer's release, and the connector inside a boundary of its own.
            let sour = soured(clock.into_inner());
            let (device, burst) = released(fencer);
            return match sour || burst {
                false => Recovery::Waits,
                true => Recovery::Ended(Box::new(Ended {
                    exit: Exit::Rerun(Rerun::Unwound),
                    device,
                    refusal: None,
                    cause: None,
                    bumped: false,
                })),
            };
        }
    };
    // An unwound sequence resumes nothing; the fencer's release keeps every command it still owns.
    let acquired = sequence.unwrap_or(Err((Exit::Rerun(Rerun::Unwound), None)));
    // No authority took the clock of an end with no tenure. It drops here, inside an unwind boundary, behind the
    // sequence's mapping of its refusal and ahead of the fencer's release in `finish`, so that no unwind of that
    // release passes a clock in this frame.
    let sour = soured(clock.into_inner());
    match finish(acquired, fencer, recovery) {
        Ok(tenure) => Recovery::Tenure(tenure),
        Err(ended) => {
            let ended = Ended { bumped, ..*ended };
            Recovery::Ended(match sour {
                true => unwound(ended),
                false => Box::new(ended),
            })
        }
    }
}

/// Ends a recovery over what its sequence acquired: the tenure with the driver `fencer` releases and the arena it
/// built its table over, or the exit with whatever `fencer` releases. It ends the running attempt of `recovery` as
/// STATUS-FOLLOWS-SEQUENCE states: completed with the tenure, through the lineage arm when the restart took it, or
/// refused with the refusal the exit carries. A success whose fencer keeps a command, and an exit with no refusal,
/// leave `recovery` as it is. The end's cause is the sequence's check, except that the attach error the fencer
/// kept stands for a check that refused behind the failed connect and names no cause of its own: the ready step of
/// a restart or a takeover, and the fresh path's host-ID step. An end with no refusal has no cause. Each arm
/// releases the fencer through `released`, behind the drops of the closures the caller lent it, each inside an
/// unwind boundary of its own: a connector the sequence never called, and a single-reach fencer's admission
/// closure. Behind a refusal, a drop that unwinds changes the end's exit to [`Rerun::Unwound`], and the refusal,
/// its cause and the released device stand. Behind a success it ends the recovery [`Rerun::Unwound`] with the
/// released driver in the place of the tenure. The authority and the fencing of that success, and of one whose
/// fencer kept a command, drop here through `discarded`, behind the end that holds what the fencer released.
fn finish<'a, P, D, C>(
    acquired: Result<Taken, Unacquired>,
    fencer: Fencer<'a, P, D, C>,
    recovery: &mut RecoveryStatus,
) -> Result<Box<Tenure<'a, P, D>>, Box<Ended<'a, D>>>
where
    P: Platform,
    D: Disk,
    C: Connect<D>,
{
    let arena = fencer.arena();
    if let Some(waited_us) = fencer.waited_us() {
        recovery.connected(waited_us);
    }
    match acquired {
        Ok(Taken {
            authority,
            fencing,
            lineage,
            enrolled,
            named,
        }) => match released(fencer) {
            (Release::Driver(disk), false) => {
                if lineage {
                    recovery.lineage();
                }
                recovery.complete();
                Ok(Box::new(Tenure {
                    authority,
                    fencing,
                    disk,
                    arena,
                    lineage,
                    enrolled,
                    named,
                }))
            }
            // DEVICE-FAILURE-HOLD: the tenure's driver stays in custody, so its session drops with a hold.
            // A success whose fencer released its driver beside a lent closure that unwound as it dropped
            // takes no tenure either: its end carries the driver for the caller's stop.
            // No tenure takes what the sequence built, so it drops here, inside an unwind boundary, with the
            // released device in the end outside it.
            (device, burst) => {
                let exit = match device {
                    Release::Driver(_) => Exit::Rerun(Rerun::Unwound),
                    Release::Outstanding(_) | Release::Unconnected | Release::Refused => {
                        Exit::Held {
                            recovery: authority.session().target(),
                        }
                    }
                };
                let held = Ended {
                    exit,
                    device,
                    refusal: None,
                    cause: None,
                    bumped: false,
                };
                let held = match burst {
                    true => unwound(held),
                    false => Box::new(held),
                };
                Err(discarded((authority, fencing, enrolled, named), held))
            }
        },
        Err((exit, refused)) => {
            let (refusal, check) = refused.unzip();
            if let Some(refusal) = refusal {
                recovery.refuse(refusal);
            }
            // The sequence's check is the cause. The attach error the fencer kept stands in its place only behind
            // the checks that refuse behind a failed connect and name no cause of their own: a sequence's ready
            // step, and its host ID step, which a restart and a takeover reach behind an install that could not
            // confirm the host identifier.
            let unnamed = matches!(
                check,
                Some(
                    Cause::Restart(restart::Check::Ready(_) | restart::Check::HostId(_))
                        | Cause::Takeover(
                            crate::failover::takeover::Check::Ready(_)
                                | crate::failover::takeover::Check::HostId(_)
                        )
                        | Cause::Fresh(fresh::Check::HostId(_))
                )
            );
            let attach = fencer.refused_attach().filter(|_| unnamed).cloned();
            let cause = attach.map(|error| Cause::Open(OpenReason::Driver(error)));
            let late = fencer.passed_deadline();
            let cause = cause.or(check).map(|cause| match late {
                true => Cause::Late(Box::new(cause)),
                false => cause,
            });
            // A sequence that refused ahead of its connect never called its connector, and the admission
            // closure of a single-reach fencer stays the caller's whether the sequence called it or not.
            // `released` drops each inside a boundary of its own: an unwind of either drop changes the exit as
            // the clock's does, and the refusal, its cause and the released device stand.
            let (device, burst) = released(fencer);
            let ended = Ended {
                exit,
                device,
                refusal,
                cause,
                bumped: false,
            };
            Err(match burst {
                true => unwound(ended),
                false => Box::new(ended),
            })
        }
    }
}

/// Releases `fencer` behind the drops of the closures its caller lent it ([`disposed`]). Returns what the
/// fencer released and whether one of those drops unwound.
fn released<'a, P, D, C>(mut fencer: Fencer<'a, P, D, C>) -> (Release<'a, D>, bool)
where
    P: Platform,
    D: Disk,
    C: Connect<D>,
{
    let burst = disposed(&mut fencer);
    (fencer.release(), burst)
}

/// Drops the closures the caller lent `fencer`, and calls neither: a connector that was never called, and
/// then the admission closure of a single-reach fencer, whether or not its sequence called it. Each is the
/// caller's value, as the serving clock is, and drops once, inside an unwind boundary of its own, apart from
/// the clock's and from the other's. What the fencer holds beside them stays in it, a connected driver among
/// it. Returns whether one of the drops unwound.
fn disposed<P, D, C>(fencer: &mut Fencer<'_, P, D, C>) -> bool
where
    P: Platform,
    D: Disk,
    C: Connect<D>,
{
    let connect = soured(fencer.uncalled());
    let admission = soured(fencer.admission());
    connect || admission
}

/// Drops what an end with no tenure leaves unused, inside an unwind boundary: the serving clock no authority
/// took, a connect no fencer was built over, or the authority and the fencing of a success that takes no
/// tenure. `ended` stands outside the
/// boundary with the device its fencer released, so that device reaches the caller's stop whatever the drop
/// does (an incarnation ends through one exit). A drop that unwinds changes the end's exit to
/// [`Rerun::Unwound`] and nothing else of it: the cause it carried stays, and an end that carried none keeps
/// the exit it had as its cause, so the refused open reads as it does behind a drop that returns. The
/// incarnation's phases pass the ends they build ahead of a sequence through it as well, with nothing connected.
pub(super) fn discarded<'a, D: Disk, U>(unused: U, ended: Box<Ended<'a, D>>) -> Box<Ended<'a, D>> {
    match soured(unused) {
        true => unwound(*ended),
        false => ended,
    }
}

/// Drops `unused` inside an unwind boundary and returns whether that drop unwound: the first half of
/// [`discarded`], for an end whose fencer is yet to be released. The clock drops ahead of that release, so no
/// unwind of it passes a clock in the frame, and `released` drops a connector that was never called the same
/// way.
fn soured<U>(unused: U) -> bool {
    contain(move || drop(unused)).is_err()
}

/// `ended` as an end whose unused value unwound as it dropped: the second half of [`discarded`]. The exit
/// reads [`Rerun::Unwound`], and the cause is the one the end carried, or the exit it had.
fn unwound<'a, D: Disk>(ended: Ended<'a, D>) -> Box<Ended<'a, D>> {
    let Ended {
        exit,
        device,
        refusal,
        cause,
        bumped,
    } = ended;
    Box::new(Ended {
        cause: cause.or(Some(Cause::Exit(exit))),
        exit: Exit::Rerun(Rerun::Unwound),
        device,
        refusal,
        bumped,
    })
}

/// The end of a role that takes no connected fencer and was given one, a waiting role or a single-reach
/// sequence: [`Exit::Fault`] with the device the fencer released. `unused`, the serving clock no sequence took,
/// drops first inside its unwind boundary, and then the admission closure a single-reach fencer still holds
/// (`released`), in the order of every end whose sequence took no clock. A drop of either that unwinds changes
/// the exit to [`Rerun::Unwound`] and keeps the fault as the end's cause, and the device stands.
fn connected<'a, P, D, C, U>(
    fencer: Fencer<'a, P, D, C>,
    unused: U,
    taker: &str,
) -> Box<Ended<'a, D>>
where
    P: Platform,
    D: Disk,
    C: Connect<D>,
{
    let exit = Exit::Fault(format!("{taker} took a fencer that had connected"));
    unsequenced(fencer, unused, exit, None)
}

fn unsequenced<'a, P, D, C, U>(
    fencer: Fencer<'a, P, D, C>,
    unused: U,
    exit: Exit,
    cause: Option<Cause>,
) -> Box<Ended<'a, D>>
where
    P: Platform,
    D: Disk,
    C: Connect<D>,
{
    let sour = soured(unused);
    let (device, burst) = released(fencer);
    let ended = Ended {
        exit,
        device,
        refusal: None,
        cause,
        bumped: false,
    };
    match sour || burst {
        true => unwound(ended),
        false => Box::new(ended),
    }
}

pub type Vet<'v, S, L> =
    &'v mut dyn FnMut(&mut Client<S, L>, Role, &VolumeRecord, &ShardRecord) -> Result<(), String>;

pub type Selected<'s, S, L> = (
    &'s Inputs,
    &'s dyn Fn(Host) -> Option<InstanceId>,
    Vet<'s, S, L>,
);

fn vetted<S: Store, L: WatermarkLog>(
    vet: Vet<'_, S, L>,
    client: &mut Client<S, L>,
    role: Role,
    (volume, shard): (&VolumeRecord, &ShardRecord),
) -> Result<(), Exit> {
    match contain(|| vet(client, role, volume, shard)) {
        Ok(Ok(())) => Ok(()),
        Ok(Err(reason)) => Err(Exit::Fault(format!("{UNVETTED}: {reason}"))),
        Err(_) => Err(Exit::Rerun(Rerun::Unwound)),
    }
}

/// What a waiting host is told: the stop flag, the view period, the nominations its host agent sends and the time
/// they expire on, and the status cell it publishes to. The three closures are the caller's values, and
/// [`stand_by`] drops them in its frame outside every unwind boundary, as it returns or as an unwind of the
/// caller's code passes them: each drops without unwinding (LENT-DROPS in [`super`]).
pub struct Signals<'w, W, N, T> {
    pub stop: &'w AtomicBool,
    /// Waits until the view period passed or `bound_us` microseconds of it passed, whichever comes first, on the
    /// clock `now` reads, and returns whether the view period passed. The arm calls it with a bound of at most
    /// [`STATUS_US`] and at most half of `window_us`, and of one microsecond at least, so it publishes and reads
    /// `nominations` between the calls of a longer period. A view period of at most [`STALE_US`] keeps a healthy wait's
    /// status fresh at the agent between role reads; a longer one ends the republication of a read once that read is
    /// [`STALE_US`] old, and the agent, which dates a status at its arrival, keeps that read's last copy fresh for
    /// [`STALE_US`] past its arrival and then holds no fresh status of the wait until a later role read publishes.
    pub period: W,
    /// Takes the pending witness of a nomination of this standby's shard. The source holds at most one witness: a
    /// witness the host's detector sends replaces an unread one, and a call takes it, so an expired witness never
    /// waits ahead of a live one. `None` when the detector sent none since the last call.
    pub nominations: N,
    /// The observer's `CLOCK_BOOTTIME` in microseconds, which a witness's `until_us` is read against. The witness
    /// was minted on the same host in the same boot. It also paces the wait's status publications.
    pub now: T,
    /// The link status cell the owner's phases publish to, which the host agent takes the waiting status from.
    pub status: &'w StatusCell,
    /// The process id and incarnation the waiting status names, as the starter gave them to this run.
    pub run: Run,
    /// The detector window in microseconds, which is the lifetime of a witness at its mint: the validated
    /// `WatchBounds::detect.h` of the host's agent. The arm bounds each call of `period` by half of it, and by one
    /// microsecond at least, so a witness delivered during a call waits at most that bound for the arm to take it,
    /// and the role read and the takeover's acceptance have the rest of its lifetime. A witness starts its takeover
    /// only while that rest covers its delivery, the role read's two store requests and the acceptance: a window
    /// whose half is shorter than those starts a takeover only for a witness delivered late in a call, and a
    /// window shorter than the role read, as one of a few microseconds is, starts none under any wait. A window
    /// below twice [`STATUS_US`] wakes the wait twice a window.
    pub window_us: u64,
    /// The caller uses `recovery` to accumulate the volume's recovery attempts across arm runs.
    /// The arm starts one attempt of kind `takeover` on `recovery` for each takeover the arm runs.
    /// Each attempt starts at the reading of `now` when `stand_by` accepted the nomination.
    /// STATUS-FOLLOWS-SEQUENCE defines when the attempt ends.
    /// A view period without a takeover preserves the existing recovery attempts.
    pub recovery: &'w mut RecoveryStatus,
    pub settling: &'w mut Settling,
}

/// The standby arm and the unnamed arm of the recovery: holds a host the records name standby, or name in no role,
/// through [`wait_with`], and calls `fencer` only inside a takeover, so a fencer that connects at its first
/// command holds no device during the wait. A controller that the caller's stage attached ahead of the records,
/// by the withheld attach (which resets and connects this host's own controller, with no host identifier, no
/// reservation command and no read or write: the WITHHELD invariant of `storage::device::spdk::withheld`), is the
/// caller's to quiesce to its proven stop ahead of the wait's
/// first status. Each view period, after the role read:
///
/// - `Role::Unnamed` or `Role::Standby`,
///   while the role read's volume record shows this host's live attach with no enrolled pair
///   and its two records pass `reconcile::records_admit_standby`, the part of the enrollment precondition they
///   decide: one [`enroll_standby`] call, which makes the local record durable through `persist` before its one
///   enrollment write and hands `persist` the key its live attach enrolls under (KEY-PER-ATTACH). A refusal keeps
///   the wait. The arm retries `enroll_standby` if the next role read still meets the enrollment precondition.
///   If `enroll_standby` finds the pair on its own volume read, it calls `persist` and writes the shard record
///   back. A host whose live attach ended, and a host whose role
///   read fails that precondition, as the host of a spare that no flip made active does, issue no further read,
///   no store write and no `persist` in the period. `enroll_standby` judges the precondition again on its own
///   reads, so a record that changes after the role read costs at most one view period.
///   The takeover requires the enrolled pair, so the witness read from `signals.nominations` waits until after the
///   enrollment period.
///   For a named standby, a missing attach, an ended attach, or a live unenrolled attach that fails
///   `records_admit_standby` makes the role read the period's last request, and the latest witness, taken by the
///   wait or still unread in `signals.nominations`, waits for the first period whose role read shows the enrolled
///   pair.
///   An enrolled named standby reads `signals.nominations` each period and runs the takeover a witness starts.
/// - `Role::Standby`, when `signals.nominations` returns a witness that `Takeover::nominated` accepts at
///   `signals.now()`: `Takeover::run` in the same period through `fencer`, over the peers `instance` resolves in
///   the period's volume record. The run judges its later volume reads against those peers: a host whose attach
///   is recorded during the run with an entry that binds no instance and is still unenrolled at such a read refuses `Volume(Events)` with no flip
///   request, which returns to the wait at step 1 and ends [`Rerun::Takeover`] after the acknowledged
///   compare-and-swap. Success returns the tenure, its authority built by
///   [`ServingAuthority::restarted`], when `fencer` releases its driver, and otherwise ends [`Exit::Held`] at the
///   new session's `(g, owner, E)` with the released device in the caller's custody. A refusal whose
///   [`Takeover::next`] is `Stop` issued no device command and returns to the wait, where a later witness starts
///   another takeover; `Restart` ends the incarnation with [`Rerun::Takeover`]. Each takeover the arm runs is one
///   attempt of `signals.recovery` (STATUS-FOLLOWS-SEQUENCE).
///   Once the volume record holds the takeover fence's mark of the shard record's owner
///   (`VolumeRecord::deposed`), the enrolled standby the shard record names starts [`Takeover::at_mark`] regardless
///   of prior attempts.
///
/// The wait and the enrollment issue no Register and no device command, and the wait issues no store write
/// (ENROLL-BEFORE-REGISTER): the takeover registers the own pair at its own step. A role read raises the client's
/// local watermark log when it shows a newer record. A role read of a restart or fresh role ends the arm with
/// [`Rerun::RoleChanged`] and a set stop flag with [`Exit::Stopped`]. A retired role keeps the arm waiting with
/// role reads only. A failed role read keeps the wait, unless the store client is withdrawn, by that read or by
/// an enrollment or takeover read before it: a withdrawn client issues no further request, so the arm ends
/// [`Rerun::Records`] and the next incarnation opens a client from the durable watermark.
///
/// STANDBY-PUBLISHES: each view period whose role read returns a waiting role (`Standby`, `Unnamed` or `Retired`)
/// publishes that read's status to `signals.status` before the period acts on it: phase `Standby`, the process id
/// and incarnation `signals.run`, the shard record's `(g, owner, E)` as its target, no tenure, and an entry with
/// no serving state, whose tenure is the one that the volume's last takeover attempt aimed to displace and absent
/// before the first attempt, and whose role is `Standby` while the volume read lists this host's enrolled pair for a live
/// attach that binds this host's instance or none, on an active volume the shard record names active, whose volume
/// record names that shard or leaves its shard unset, and `Unrecorded` otherwise, with `named` and `volume_state` from the same records, the recovery part of the volume's last attempt
/// while its kind is `Takeover`, and every other field absent or unavailable. The
/// arm waits out a view period in calls of `signals.period` bounded by the smaller of [`STATUS_US`] and half of
/// `signals.window_us`, and by one microsecond at least. After each call that returns before the period passed, and
/// after a failed role read, it publishes the last successful read's status again once its last accepted publication is
/// [`STATUS_US`] old or the cell refused it, while that read is less than [`STALE_US`] old, so the gap between accepted
/// publications is [`STATUS_US`] plus the time of the calls, the role read and the act between them. The agent dates a
/// status at its arrival, so it can hold a republished read for up to [`STALE_US`] past that read's last republication.
/// A witness that `signals.nominations` returns between the calls ends the period, so the arm takes a witness within
/// half a detector window of its delivery, and the role read and the takeover follow in the other half while the
/// witness is live, where that half covers them (`Signals::window_us`); at most one role read is added per witness the
/// agent sends. A set stop flag ends the period at the next call. Publishing adds no store request, no store write and
/// no device command.
///
/// LOCAL-CHECK: each view period whose role read passes [`recorded`] calls `restart::bound` once, with `local` and
/// that read's volume record, which is the call [`Takeover::run`] makes as its step 2.
/// The wait counts consecutive view periods in which the local check refuses, even across separate calls.
/// From a count of [`LOCAL_REFUSALS`] the arm publishes the status [`standing`] builds with `refused` true.
/// `restart::bound` reads `local` and checks its record against the role read's volume record.
///
/// `local` reads the record `persist` makes durable, replacements during this call included; one owner lock
/// behind both gives that.
///
/// If `fencer` holds a device at entry, the arm returns that device with [`Exit::Fault`] before the first view
/// period.
///
/// `clock` goes into the authority of a takeover's tenure. A return with no tenure whose takeover took no clock
/// drops it inside an unwind boundary ahead of the fencer's release, the return of a fencer that held a device
/// at entry among them. One return releases first, as [`recover`] states for its ends: a
/// takeover that succeeded and takes no tenure releases first and drops the clock inside the authority it
/// discards. The closures the caller lent the fencer drop as [`recover`] states, each inside a boundary of its
/// own: a drop of any of them that unwinds changes the exit of the end that holds what the fencer released to
/// [`Rerun::Unwound`] and keeps its cause and its device ([`Ended::cause`]), and a takeover that acquired its
/// tenure beside a lent closure whose drop unwinds ends as a success of [`recover`] does, with its driver. An
/// unwind of the caller's code inside the wait is caught at the wait's call: the clock, each closure the caller
/// lent the fencer and then the rest of the fencer, which holds no disk there, drop inside unwind boundaries of
/// their own, and the unwind goes on with its own payload, past the wait's other values, which LENT-DROPS in
/// [`super`] holds to a drop that does not unwind.
///
/// [`Takeover::next`]: crate::failover::takeover::Takeover::next
#[expect(
    clippy::too_many_arguments,
    reason = "the arms take both gates, the standby's inputs, its two record sources, the fencer and the signals"
)]
pub fn stand_by<'a, P, D, C, S, L, R, K, W, N, T>(
    (host, standby, time): (&HostGate, &StandbyGate, &time_namespace::Source<'_>),
    (inputs, instance, vet): Selected<'_, S, L>,
    (client, plane): (&mut Client<S, L>, &mut K),
    local: &R,
    (mut persist, attached): (
        impl FnMut(ReservationKey) -> Result<LocalRecord, AdmissionError>,
        &mut dyn FnMut() -> bool,
    ),
    mut fencer: Fencer<'a, P, D, C>,
    clock: Box<dyn ServingClock>,
    signals: Signals<'_, W, N, T>,
) -> Result<Box<Tenure<'a, P, D>>, Box<Ended<'a, D>>>
where
    P: Platform,
    D: Disk,
    C: Connect<D>,
    S: Store,
    L: WatermarkLog,
    R: LocalSource,
    K: ControlPlane,
    W: FnMut(u64) -> bool,
    N: FnMut() -> Option<Revalidated>,
    T: FnMut() -> u64,
{
    if let Err(refused) = time_namespace::check(time) {
        let exit = Exit::Rerun(Rerun::TimeNamespace);
        let cause = Cause::TimeNamespace(refused);
        return Err(unsequenced(fencer, clock, exit, Some(cause)));
    }
    // A waiting role takes no connected fencer. The fault's end holds the driver or the table the fencer
    // released, so the clock no wait will use drops inside an unwind boundary ahead of that release.
    if fencer.holds_device() {
        return Err(connected(fencer, clock, "a waiting role"));
    }
    let Signals {
        stop,
        mut period,
        nominations,
        now,
        status,
        run,
        window_us,
        recovery,
        settling,
    } = signals;
    let holder = *inputs.holder();
    let now = RefCell::new(now);
    let now = || (now.borrow_mut())();
    let plane = RefCell::new(plane);
    let listed = |volume: &VolumeId| listed_within(&mut **plane.borrow_mut(), volume, now);
    let attachments = Attachments(&listed);
    let publisher = Publisher {
        cell: status,
        last: Cell::new(None),
        announced: Cell::new(false),
    };
    let unenrolled = |volume: &VolumeRecord, shard: &ShardRecord| {
        volume.live(holder.host).is_some()
            && volume.enrolled(holder.host).is_none()
            && records_admit_standby(shard, volume, holder.host)
    };
    let stated = inputs.stated().map(|limits| StatedLimits {
        admitted: true,
        ..limits
    });
    let restates = |volume: &VolumeRecord, shard: &ShardRecord| {
        stated.is_some()
            && volume.enrolled(holder.host).is_some()
            && volume.stated(holder.host) != stated
            && records_admit_standby(shard, volume, holder.host)
    };
    // A witness that arrives within a view period ends the period, so the role read and the takeover follow while
    // it is live; the latest witness the source sends replaces one the arm took and has yet to use.
    let nominations = RefCell::new(nominations);
    let pending = Cell::new(None);
    // WINDOW-WAIT: what the serving clock read behind the takeover's preempt.
    let preempted = Cell::new(None);
    let witness = || {
        let taken = pending.take();
        (nominations.borrow_mut())().or(taken)
    };
    // A delivered witness waits unread for at most half its lifetime, and the role read has the other half.
    let bound = STATUS_US.min(window_us / 2).max(1);
    let mut wait = || {
        while !period(bound) && !stop.load(Ordering::Acquire) {
            publisher.again(now());
            if let Some(arrived) = (nominations.borrow_mut())() {
                pending.set(Some(arrived));
                break;
            }
        }
    };
    // A takeover's refusal that ends the incarnation leaves the wait as its exit with the refusal's class.
    let act = |read: Surveyed, client: &mut Client<S, L>| {
        if let Ok((_, _, shard)) = &read {
            settling.read(shard);
        }
        let arrived = match &read {
            Ok((Role::Standby { .. }, volume, _)) if volume.enrolled(holder.host).is_some() => {
                witness()
            }
            _ => None,
        };
        let seen = match &read {
            Ok((Role::Unnamed | Role::Standby { .. }, volume, shard))
                if unenrolled(volume, shard) =>
            {
                Some(attached())
            }
            _ => None,
        };
        let owed = match &read {
            Ok((Role::Unnamed | Role::Standby { .. }, volume, shard)) => (volume
                .enrolled(holder.host))
            .filter(|_| volume.live(holder.host).is_some())
            .filter(|_| records_admit_standby(shard, volume, holder.host)),
            _ => None,
        };
        let renews = match &read {
            Ok((role @ (Role::Unnamed | Role::Standby { .. }), volume, shard))
                if restates(volume, shard) =>
            {
                Some((*role, volume.clone(), *shard))
            }
            _ => None,
        };
        let mut stood = None;
        if let Ok((Role::Unnamed | Role::Standby { .. } | Role::Retired, volume, shard)) = &read {
            let read_us = now();
            let attempt = recovery.takeover(read_us);
            let refusals = match arrived {
                Some(_) => recovery.refusals(),
                None => match local_check(&holder, local, (volume, shard), recovery) {
                    Ok(refusals) => refusals,
                    Err(exit) => return Some(Err(exit)),
                },
            };
            let refused = refusals >= LOCAL_REFUSALS;
            let records = (volume, shard);
            let standing = standing((&holder, inputs.shard(), run), records, attempt, refused);
            let standing = match seen {
                Some(false) => detached(standing),
                _ => standing,
            };
            publisher.publish(standing, read_us);
            stood = Some((standing, read_us));
        }
        if let Some(seen) = seen {
            // A refusal keeps the wait. The call may have committed its enrollment or withdrawn the client, so
            // the next view period's role read determines whether `stand_by` retries `enroll_standby`, writes
            // the shard record back, keeps waiting, or exits.
            if seen {
                if let Ok((role, volume, shard)) = &read
                    && let Err(exit) = vetted(&mut *vet, client, *role, (volume, shard))
                {
                    return Some(Err(exit));
                }
                // When `inputs.stated()` supplies limits, `enroll_standby` records them with `admitted: true` in the
                // pair it adds.
                let enrolling = match stated {
                    Some(admitted) => Enrolling::from((&holder, admitted)),
                    None => Enrolling::from(&holder),
                };
                let enrolled = enroll_standby(
                    standby,
                    inputs.shard(),
                    enrolling,
                    &inputs.bounds(),
                    client,
                    &mut persist,
                );
                if let Ok(pair) = enrolled {
                    recovery.settle(pair, Barrier::Settled);
                }
            }
            return None;
        }
        let ended = (|| match read {
            Err(_) => {
                publisher.again(now());
                None
            }
            Ok((Role::Restart | Role::Fresh, ..)) => Some(Err(Exit::Rerun(settling.changed()))),
            Ok((Role::Retired, ..)) => None,
            Ok((Role::Unnamed, ..)) => None,
            Ok((Role::Standby { .. }, volume, _)) if volume.enrolled(holder.host).is_none() => None,
            Ok((role @ Role::Standby { .. }, volume, shard)) => {
                let target = Target::of(&shard);
                let kept = recovery.takeover(now()).filter(|(part, at)| {
                    part.outcome == Some(RecoveryOutcome::Refused) && *at == target
                });
                let marked = volume.deposed(shard.owner).map(|_| Revalidated {
                    shard: inputs.shard(),
                    target,
                    until_us: 0,
                });
                #[cfg(test)]
                let (kept, marked) = match NO_RETRY.with(Cell::get) {
                    true => (None, None),
                    false => (kept, marked),
                };
                let armed = kept.is_some() || marked.is_some();
                let newer = |fresh: &Revalidated| {
                    (fresh.target.generation, fresh.target.attempts)
                        > (target.generation, target.attempts)
                };
                let fresh =
                    arrived.filter(|fresh| !armed || fresh.target == target || newer(fresh));
                let peers = match fresh.is_some() || marked.is_some() {
                    true => inputs::peers(&holder, &volume, instance),
                    false => None,
                };
                let started = peers.as_deref().and_then(|peers| {
                    let accepted_us = now();
                    let nominated = fresh.and_then(|fresh| {
                        let takeover =
                            inputs::takeover(inputs, peers, &fresh, accepted_us, attachments)?;
                        Some((fresh, takeover))
                    });
                    let at_mark = || {
                        let mark = marked?;
                        Some((mark, inputs::at_mark(inputs, peers, &mark, attachments)?))
                    };
                    let (witness, takeover) = nominated.or_else(at_mark)?;
                    if !publisher.accepted() {
                        pending.set(fresh);
                        return None;
                    }
                    Some((witness.target, accepted_us, takeover))
                });
                if let Some((target, accepted_us, _)) = &started {
                    if let Err(exit) = vetted(&mut *vet, client, role, (&volume, &shard)) {
                        return Some(Err(exit));
                    }
                    recovery.start_takeover(*target, *accepted_us);
                }
                // An unwound takeover resumes nothing; the fencer's release keeps every command it still owns.
                let ran = started.map(|(_, _, takeover)| {
                    let recovering =
                        Status::idle(inputs.shard(), holder.volume, run, Phase::Recovering);
                    client.watch(Some(gaining(status, recovering)));
                    let ran = contain(|| {
                        let read = || clock.now_us();
                        let mut timed = Timed::over(&mut fencer, &read);
                        let vet = |client: &mut Client<S, L>,
                                   volume: &VolumeRecord,
                                   shard: &ShardRecord| {
                            vet(client, role, volume, shard)
                        };
                        let ran = takeover.run_vetted(client, local, &mut timed, vet);
                        preempted.set(timed.since);
                        ran
                    });
                    client.watch(None);
                    (takeover, ran)
                });
                // A period that took a witness made no check of its own, so the takeover's second step is its check.
                let checked = match &ran {
                    Some((_, Ok(Ok(_)))) => Some(true),
                    Some((_, Ok(Err(refused)))) => refused.local_check(),
                    Some((_, Err(_))) | None => None,
                };
                let ended = match ran {
                    None => None,
                    Some((_, Ok(Ok(restarted)))) => Some(Ok(Ok(restarted))),
                    Some((takeover, Ok(Err(refused)))) => match takeover.next(&refused) {
                        // The wait goes on, so the refusal ends its attempt here; the others end in `finish`.
                        Next::Stop => {
                            recovery.refuse(RecoveryRefusal::from(&refused));
                            None
                        }
                        Next::Restart(_) => {
                            let class = RecoveryRefusal::from(&refused);
                            let rerun = match refused.recovery {
                                Some(_) => Rerun::Takeover,
                                None => settling.changed(),
                            };
                            let cause = Cause::Takeover(refused.check.clone());
                            Some(Ok(Err((Exit::Rerun(rerun), Some((class, cause))))))
                        }
                    },
                    Some((_, Err(_))) => Some(Err(Exit::Rerun(Rerun::Unwound))),
                };
                match (arrived, checked) {
                    (Some(_), Some(passed)) => {
                        recovery.checked(!passed);
                    }
                    (Some(_), None) if ended.is_none() => {
                        if let Err(exit) = local_check(&holder, local, (&volume, &shard), recovery)
                        {
                            return Some(Err(exit));
                        }
                    }
                    _ => {}
                }
                ended
            }
        })();
        if let (None, Some((role, volume, shard)), Some(admitted)) = (&ended, &renews, stated) {
            let refused = vetted(&mut *vet, client, *role, (volume, shard)).err();
            let unadmitted = StatedLimits {
                admitted: false,
                ..admitted
            };
            let limits = match &refused {
                None => Some(admitted),
                Some(Exit::Fault(_)) => {
                    Some(unadmitted).filter(|limits| volume.stated(holder.host) != Some(*limits))
                }
                Some(_) => None,
            };
            if let Some(limits) = limits {
                let enrolling = Enrolling::from((&holder, limits));
                let bounds = inputs.bounds();
                let renewed = enroll_standby(
                    standby,
                    inputs.shard(),
                    enrolling,
                    &bounds,
                    client,
                    &mut persist,
                );
                if let Ok(pair) = renewed {
                    recovery.settle(pair, Barrier::Settled);
                }
            }
            if let Some(exit) = refused {
                return Some(Err(exit));
            }
        }
        // Takeover takes precedence over shard write-back in each view period.
        if let (None, Some(pair)) = (&ended, owed) {
            let stage = recovery.barrier(pair);
            if matches!(stage, Barrier::Unread | Barrier::Owed(_)) {
                let stage = write_back(client, inputs.shard(), stage);
                recovery.settle(pair, stage);
                if let (Barrier::Refused, Some((standing, read_us))) = (stage, stood) {
                    publisher.publish(unwritten(standing), read_us);
                }
            }
        }
        ended
    };
    // The caller's code that the wait calls outside its boundary may unwind through this call: the view period,
    // the witness clock, the persist step, a store request of the enrollment, the lookup a takeover asks. The
    // clock would then drop in this frame as that unwind passes it, and the fencer with the closures its caller
    // lent it, where a drop that unwinds is a second panic and aborts the process. So the unwind is caught with
    // its payload kept; the clock, each lent closure (`disposed`) and then the rest of the fencer are dropped,
    // each inside an unwind boundary of its own; and the same payload resumes. The fencer holds no disk on
    // that path.
    let waited = catch_unwind(AssertUnwindSafe(|| {
        wait_with(
            host,
            (inputs.shard(), &holder),
            client,
            stop,
            &mut wait,
            act,
        )
    }));
    let waited = match waited {
        Ok(waited) => waited,
        Err(payload) => {
            let _ = contain(move || drop(clock));
            let _ = disposed(&mut fencer);
            let _ = contain(move || drop(fencer));
            resume_unwind(payload)
        }
    };
    let unacquired = match waited {
        Ok(Ok(restarted)) => {
            return finish(
                Ok(serving(inputs, clock, restarted, preempted.get())),
                fencer,
                recovery,
            );
        }
        Ok(Err(refused)) => refused,
        Err(exit) => (exit, None),
    };
    // No authority took the clock. The end may hold the driver or the table the takeover's fencer released, so
    // the clock drops inside an unwind boundary, and ahead of that release, whose uncalled connector drops inside
    // a boundary of its own: the end reaches the caller's stop either way, and no unwind passes the clock.
    let sour = soured(clock);
    finish(Err(unacquired), fencer, recovery).map_err(|ended| match sour {
        true => unwound(*ended),
        false => ended,
    })
}

/// `LOCAL_REFUSALS` sets the threshold for reporting a refused local check.
pub(crate) const LOCAL_REFUSALS: u32 = 3;

fn local_check(
    holder: &Holder,
    local: &impl LocalSource,
    (volume, record): (&VolumeRecord, &ShardRecord),
    recovery: &mut RecoveryStatus,
) -> Result<u32, Exit> {
    if !recorded(holder, volume, record) {
        return Ok(recovery.checked(false));
    }
    match contain(|| restart::bound(holder, local, volume)) {
        Ok(checked) => Ok(recovery.checked(checked.is_err())),
        Err(_) => Err(Exit::Rerun(Rerun::Unwound)),
    }
}

/// One step of the shard write-back a waiting process owes for its host's enrolled pair, from `stage`: one read of
/// the shard record and at most one exact-version write of the value that read returned. Returns the next stage.
fn write_back<S: Store, L: WatermarkLog>(
    client: &mut Client<S, L>,
    shard: Shard,
    stage: Barrier,
) -> Barrier {
    let Ok(read) = client.read::<ShardRecord>(Key::Shard(shard)) else {
        return stage;
    };
    let first = match stage {
        Barrier::Owed(first) if read.version() > first => return Barrier::Settled,
        Barrier::Owed(first) => first,
        _ => read.version(),
    };
    match client.replace(&read, *read.value()) {
        Ok(_) | Err(StoreError::Refused(Unwritten::Condition)) => Barrier::Settled,
        Err(
            StoreError::Unknown
            | StoreError::Unavailable
            | StoreError::Refused(Unwritten::Unsent)
            | StoreError::Regression(_)
            | StoreError::Withdrawn
            | StoreError::Namespace
            | StoreError::Log,
        ) => Barrier::Owed(first),
        Err(_) => Barrier::Refused,
    }
}

/// `detached` sets the readiness on `standing`'s entry to `Detached`.
fn detached(standing: Status) -> Status {
    let entry = standing.entry.map(|entry| VolumeEntry {
        readiness: Some(Readiness::Detached),
        ..entry
    });
    Status { entry, ..standing }
}

fn unwritten(standing: Status) -> Status {
    let store = StoreOutcomes {
        refused: Some(1),
        ..StoreOutcomes::UNAVAILABLE
    };
    let entry = (standing.entry).map(|entry| VolumeEntry { store, ..entry });
    Status { entry, ..standing }
}

fn recorded(holder: &Holder, volume: &VolumeRecord, record: &ShardRecord) -> bool {
    let active = record.active == holder.volume;
    let current = matches!(volume_state(record, volume), Ok(VolumeState::Active));
    let enrolled = (volume.enrolled(holder.host))
        .is_some_and(|pair| restart::enrolled(holder, volume, pair).is_ok());
    active && current && enrolled && record.storable()
}

/// The status a waiting host publishes for one view period's role read: phase `Standby` at the shard record's
/// `(g, owner, E)`, and an entry whose role is `Standby` while the volume read lists this host's enrolled pair for a
/// live attach that binds this host's instance or none (INSTANCE-BOUND, `restart::enrolled`), on an active volume the
/// shard record names active, whose volume record names that shard or leaves its shard unset, and for which
/// [`ShardRecord::storable`] holds, and `Unrecorded` otherwise. The entry's `named` and `volume_state` come from the same
/// two records. `attempt` is [`RecoveryStatus::takeover`]'s value: the last takeover's recovery part and the
/// `(g, owner, E)` its nomination named. The entry carries that part and, as its tenure, the `(g, 2E)` that
/// [`held_tenure`] gives that target (WAITING-TARGET in `failover::report`). When `attempt` is `None`, the entry
/// reports tenure `None` and recovery `RecoveryPart::UNAVAILABLE`. The entry takes its remaining fields from
/// [`VolumeEntry::unobserved`].
/// When `refused` is true and [`recorded`] holds, the entry reads role `Unrecorded`, tenure `None` and recovery
/// [`RecoveryPart::LOCAL_REFUSED`].
pub(crate) fn standing(
    (holder, shard, run): (&Holder, Shard, Run),
    (volume, record): (&VolumeRecord, &ShardRecord),
    attempt: Option<(RecoveryPart, Target)>,
    refused: bool,
) -> Status {
    let recorded = recorded(holder, volume, record);
    let role = match recorded && !refused {
        true => RecordedRole::Standby,
        false => RecordedRole::Unrecorded,
    };
    let (recovery, tenure) = match (recorded && refused, attempt) {
        (true, _) => (RecoveryPart::LOCAL_REFUSED, None),
        (false, Some((part, target))) => (part, held_tenure(target)),
        (false, None) => (RecoveryPart::UNAVAILABLE, None),
    };
    let active = record.active == holder.volume;
    let entry = VolumeEntry {
        role: Some(role),
        tenure,
        volume_state: Some(volume.state),
        named: Some(active && record.standby == Some(holder.host)),
        recovery,
        ..VolumeEntry::unobserved(holder.volume, shard)
    };
    Status {
        target: Some(Target::of(record)),
        entry: Some(entry),
        ..Status::idle(shard, holder.volume, run, Phase::Standby)
    }
}

/// The caller hands the status over with [`hand_over`] and finishes or abandons the hand-over before the volume's
/// next incarnation starts (the STARTING-ORDER rule of [`super`]), so the hand-over never replaces a successor's
/// untaken status in the cell; the status carries `run`'s incarnation, by which the agent drops it once it has taken
/// a successor's status.
pub fn held_status(
    (holder, shard, run): (&Holder, Shard, Run),
    exit: &Exit,
    recovery: &RecoveryStatus,
    now_us: u64,
) -> Option<Status> {
    let Exit::Held { recovery: target } = *exit else {
        return None;
    };
    let entry = VolumeEntry {
        role: Some(RecordedRole::Owner),
        tenure: Some(held_tenure(target)?),
        phase: Some(Phase::Held),
        ended: Some(Exited::Held),
        recovery: recovery.recovery(now_us),
        ..VolumeEntry::unobserved(holder.volume, shard)
    };
    let built = match entry.held_shape()? {
        HeldShape::BumpUnsent => recovery.unsent(),
        _ => true,
    };
    built.then(|| Status {
        target: Some(target),
        entry: Some(entry),
        ended: Some(Exited::Held),
        ..Status::idle(shard, holder.volume, run, Phase::Held)
    })
}

/// The final status of an incarnation whose bring-up held on a warm load that ended `unloadable`, `collided` or
/// `metadata-failed` (HELD-LOAD), for the volume of `holder` and the run `run`: phase `Held` with no tenure,
/// `target` the `(g, owner, E)` of the tenure the incarnation's own sequence acquired, the exit label `held`, and
/// the entry [`VolumeEntry::held_load`] names. The entry's tenure is the `(g, 2E)` of that tenure's session, and it
/// carries the ending's label, the refusal of an unloadable load with its cause where the warm report names one,
/// neither for the other two, the retention account of `load`, a served count of zero and the recovery part
/// `recovery` reads at `now_us`.
/// `None` for every other end: an exit other than [`Exit::Held`], no refused load, a load whose tenure completed
/// a read, a `collided` or `metadata-failed` load with no account, beside a refusal or a cause, or beside a
/// `recovery` that reads `refused` or `running` or names a check, a next step or a store class, an `unloadable`
/// load with no refusal or beside a `recovery` that reads `refused`, any other label, a load whose cause and class do
/// not pair ([`VolumeEntry::classed`]), and a target at `E = 0`.
///
/// The status carries no tenure, so no heartbeat entry, progress baseline or count derives from it
/// (REPORTS-CONFER-NO-AUTHORITY). [`bring_up`](super::serve::bring_up) is the caller: it reads `load` from the
/// owner it returns in custody ([`Unbrought::refused_load`](super::serve::Unbrought::refused_load)), takes
/// `recovery` as [`recover`] or [`stand_by`] left it for the sequence that acquired the tenure, and hands the
/// status over with [`hand_over`] before it returns, so before its caller tears the owner down. Where the cold
/// fallback's verdict is a drop it withholds the status instead: [`fall_back`](super::fallback::fall_back) gives it
/// to the supervisor only where its result establishes that the clear did not commit and cannot, so a clear that
/// commits and one whose outcome stays unknown publish none. The supervisor
/// finishes or abandons a hand-over that failed
/// ([`Unbrought::unpublished`](super::serve::Unbrought::unpublished)) before the volume's next incarnation starts,
/// as for [`held_status`].
pub fn held_load_status(
    (holder, shard, run): (&Holder, Shard, Run),
    (exit, load): (&Exit, Option<RefusedLoad>),
    recovery: RecoveryStatus,
    now_us: u64,
) -> Option<Status> {
    let Exit::Held { recovery: target } = *exit else {
        return None;
    };
    let load = load?;
    let entry = VolumeEntry {
        role: Some(RecordedRole::Owner),
        tenure: Some(held_tenure(target)?),
        phase: Some(Phase::Held),
        ended: Some(Exited::Held),
        metadata: Some(load.metadata),
        load_refusal: load.refusal,
        load_cause: load.cause,
        clock_class: load.class,
        retention: load.retention,
        recovery: recovery.recovery(now_us),
        served: Some(load.served),
        ..VolumeEntry::unobserved(holder.volume, shard)
    };
    entry.held_load().then(|| Status {
        target: Some(target),
        entry: Some(entry),
        ended: Some(Exited::Held),
        ..Status::idle(shard, holder.volume, run, Phase::Held)
    })
}

/// The parked status of an incarnation whose fresh first acquisition refused with a request to retire
/// (REQUEST-PARK): `exit` is [`Exit::Retire`], and the last attempt `recovery` reads is a refused one of kind
/// `fresh`, as [`recover`] left it for the incarnation that ended with `exit`. The status is the one `early_end`
/// builds in the phase `Parked`, with the request's `(g, owner, E)` as its target. The entry holds the recovery part
/// `recovery` reads at `now_us`: kind `fresh`, outcome `refused`, the refusal's check, the next step `flip` and
/// the store class of a check that has one. The sequence acquired no tenure and built no serving authority, so the
/// entry names no tenure and no serving state and holds no flip flag: the zone loop joins it to no shard and reads
/// no request from it.
///
/// `None` for every other end: another exit, and an end whose last attempt is no refused one of kind `fresh`
/// ([`fresh_request`]). The builder takes no role: its caller admits a fresh acquisition alone, a role read of
/// `Role::Fresh` or a restart role's resumed first acquisition, and the builder requires a refused fresh attempt.
pub(super) fn fresh_request_status(
    key: (&Holder, Shard, Run),
    exit: &Exit,
    recovery: &RecoveryStatus,
    now_us: u64,
) -> Option<Status> {
    let Exit::Retire(target) = *exit else {
        return None;
    };
    fresh_request(exit, recovery).then(|| {
        let part = recovery.recovery(now_us);
        early_end(key, (Phase::Parked, exit), Some(target), (None, part))
    })
}

/// Whether an end is one [`fresh_request_status`] builds a status for: `exit` is [`Exit::Retire`], and the last
/// attempt `recovery` reads is a refused one of kind `fresh`. The judgment reads no clock and builds no status, so
/// a caller that dates the status at a reading of its own takes that reading behind it, and builds the status once.
pub(super) fn fresh_request(exit: &Exit, recovery: &RecoveryStatus) -> bool {
    let part = recovery.recovery(0);
    matches!(exit, Exit::Retire(_))
        && part.kind == Some(RecoveryKind::Fresh)
        && part.outcome == Some(RecoveryOutcome::Refused)
}

/// What a bring-up that ended short of `Live` reads of the owner in its custody for the entry of its request to
/// retire, each through a reading that takes no clock sample: the `(g, a)` of the tenure's session, the serving
/// machine's state, its flip request and its withdrawal cause.
pub(super) type Risen = (
    (ShardGeneration, ActivatedEpoch),
    State,
    Option<Target>,
    Option<crate::failover::serving::Cause>,
);

/// The parked status of an incarnation whose bring-up ended short of `Live` with a request to retire
/// (REQUEST-PARK): `exit` is [`Exit::Retire`], `risen` is what the owner in the bring-up's custody reads of its
/// tenure and of its authority, and `metadata` is the metadata outcome of its volume. The status is the one
/// `early_end` builds in the phase `Parked`, with the request's `(g, owner, E)` as its target. The entry holds the
/// tenure's `(g, a)`, the authority's state, its flip flag and its withdrawal, the metadata outcome and the recovery
/// part `recovery` reads at `now_us`, for the sequence that acquired the tenure. The zone loop reads the request from
/// those fields, as it reads a serving owner's: a flip flag, or metadata `foreign-format` beside a state that
/// stands on a shard of shared reach. The entry's other flags that a serving state makes readable, readiness
/// withheld among them, are read at a clock sample or by serving duties, which this end has none of, and stay
/// unobserved. `None` for every exit other than [`Exit::Retire`].
pub(super) fn short_request_status(
    key: (&Holder, Shard, Run),
    exit: &Exit,
    (risen, metadata): (Risen, MetadataOutcome),
    recovery: RecoveryStatus,
    now_us: u64,
) -> Option<Status> {
    let Exit::Retire(target) = *exit else {
        return None;
    };
    let (tenure, state, flip, withdrawal) = risen;
    let read = (Some(Metadata::from(&metadata)), recovery.recovery(now_us));
    let status = early_end(key, (Phase::Parked, exit), Some(target), read);
    let entry = VolumeEntry {
        tenure: Some(tenure),
        serving: Some(state),
        flip: flip.is_some(),
        withdrawal: withdrawal.map(Withdrawal::from),
        ..status.entry?
    };
    Some(Status {
        entry: Some(entry),
        ..status
    })
}

/// The status of an end ahead of serving that carries an owner's entry with no tenure: the final status of an early
/// end (EARLY-END), the parked status of [`uncompletable_status`], the parked status of a request to retire
/// ([`fresh_request_status`], and [`short_request_status`], which sets the entry's tenure, serving state, flip flag
/// and withdrawal behind this call) and the status that [`device_status`] builds,
/// which sets the entry's tenure behind this call. For the volume of `holder` and the run `run`:
/// phase `phase` with no
/// tenure, the label of `exit`, `target`, and an entry with no tenure whose role is `Owner`, whose phase and exit
/// label are the status's, and which holds `metadata` and the recovery part `recovery`. Every other field of the
/// entry is absent or unavailable (NO-INVENTED-VALUES), so the entry has none of the held shapes.
fn early_end(
    (holder, shard, run): (&Holder, Shard, Run),
    (phase, exit): (Phase, &Exit),
    target: Option<Target>,
    (metadata, recovery): (Option<Metadata>, RecoveryPart),
) -> Status {
    let ended = Some(Exited::from(exit));
    let entry = VolumeEntry {
        role: Some(RecordedRole::Owner),
        metadata,
        recovery,
        phase: Some(phase),
        ended,
        ..VolumeEntry::unobserved(holder.volume, shard)
    };
    Status {
        target,
        entry: Some(entry),
        ended,
        ..Status::idle(shard, holder.volume, run, phase)
    }
}

/// The final status of an incarnation whose fresh first acquisition refused with no retirement request and reruns
/// (EARLY-END): `exit` is [`Rerun::Records`] or [`Rerun::Unactivated`], and the last attempt `recovery` reads is a
/// refused one of kind `fresh`, as [`recover`] left it for the incarnation that ended with `exit`. The status has
/// the phase `Starting`, the phase of the one status that incarnation published, and no target: the refusal names
/// no `(g, owner, E)`. Its entry holds the role `Owner`, as the role read gave it, and the recovery part `recovery`
/// reads at `now_us`: kind `fresh`, outcome `refused`, the refusal's check and its next step.
///
/// A request to retire parks on its own status. A refused `fresh` attempt supplies a refusal status when `exit` is
/// `Rerun::Records` or `Rerun::Unactivated`.
pub(super) fn fresh_rerun_status(
    key: (&Holder, Shard, Run),
    exit: &Exit,
    recovery: &RecoveryStatus,
    now_us: u64,
) -> Option<Status> {
    let part = recovery.recovery(now_us);
    let sequence =
        part.kind == Some(RecoveryKind::Fresh) || part.check == Some(RecoveryCheck::Unheld);
    let refused = sequence && part.outcome == Some(RecoveryOutcome::Refused);
    let reruns = matches!(exit, Exit::Rerun(Rerun::Records | Rerun::Unactivated));
    (refused && reruns).then(|| early_end(key, (Phase::Starting, exit), None, (None, part)))
}

/// Whether `exit` parks a shared-reach restart on a shard record that no host can complete on: the restart refused
/// the record's named checkpoint, which the volume's layout cannot hold ([`Check::Named`]), or its page cap, which
/// lies below the encoded empty coverage page (the `PageCap` of [`Check::Coverage`]). Both are checks of
/// [`restart::completable`], which a restart that reaches them and a takeover's first step refuse until the
/// record is rewritten; the lineage arm judges the record of its last shard read by them again, behind its bump
/// (LAST-READ-JUDGED in `failover::restart`): a page cap it refuses there takes the same exit and this park, and a
/// checkpoint it refuses there ends held as the arm's confirmation, whose rerun refuses `Named` at step 2. The
/// host knows such a refusal as a fact of the record, so the park behind the end that holds its
/// status publishes ([`uncompletable_status`]) and ends once a read of the restart role returns a record that
/// passes the checks of that function (ONE-EXIT in `incarnation`).
pub(super) fn uncompletable(exit: &Exit) -> bool {
    use FenceRefused::Fencing as Fenced;
    let Exit::Refused(Refusal::Restart(check)) = exit else {
        return false;
    };
    matches!(
        check,
        Check::Named | Check::Coverage(Fenced(FencingRefusal::PageCap))
    )
}

/// The parked status of a shared-reach restart refused on a shard record that no host can complete on
/// ([`uncompletable`]), for
/// the volume of `holder` and the run `run`: phase `Parked` with the label of `exit`, no tenure and no target, since
/// the status stands for no session and the park for no `(g, owner, E)`. Its entry holds the role `Owner`, as the
/// role read gave it, and the recovery part of `recovery`, as [`recover`] left it for the
/// incarnation that ended with `exit`: kind `restart`, outcome `refused`, the label of the refused check (`named`
/// or `coverage`) and its next step (`stop` for the named checkpoint, `hold` for the page cap, whose refusal
/// names its read tenure as the recovery hint), with no age, since the park publishes this one status for its
/// life. The agent's silence rule sets this status aside while its receipt is at most `STALE_US` old, as it does
/// every `Parked` status (`Agent::healthy`), and the park publishes it each status period; the entry gives a
/// report the check the restart refused. `None` for every other exit.
pub(super) fn uncompletable_status(
    key: (&Holder, Shard, Run),
    exit: &Exit,
    recovery: &RecoveryStatus,
) -> Option<Status> {
    let part = RecoveryPart {
        age_us: None,
        ..recovery.recovery(0)
    };
    uncompletable(exit).then(|| early_end(key, (Phase::Parked, exit), None, (None, part)))
}

pub(super) fn unheld_status(
    (holder, shard, run): (&Holder, Shard, Run),
    exit: &Exit,
    recovery: &RecoveryStatus,
) -> Option<Status> {
    let Exit::Refused(Refusal::Restart(Check::Unheld)) = exit else {
        return None;
    };
    let part = RecoveryPart {
        age_us: None,
        ..recovery.recovery(0)
    };
    let refused =
        (part.outcome, part.check) == (Some(RecoveryOutcome::Refused), Some(RecoveryCheck::Unheld));
    refused.then(|| {
        let entry = VolumeEntry {
            role: Some(RecordedRole::Owner),
            recovery: part,
            ..VolumeEntry::unobserved(holder.volume, shard)
        };
        let starting = Status {
            entry: Some(entry),
            ..Status::idle(shard, holder.volume, run, Phase::Starting)
        };
        starting.parked(exit)
    })
}

pub(super) fn device_status(key: (&Holder, Shard, Run), exit: &Exit) -> Option<Status> {
    let Exit::Refused(Refusal::Device { outcome, tenure }) = exit else {
        return None;
    };
    let read = (Some(Metadata::from(outcome)), RecoveryPart::UNAVAILABLE);
    let mut status = early_end(key, (Phase::Parked, exit), Some(*tenure), read);
    status.entry.as_mut()?.tenure = Some(held_tenure(*tenure)?);
    Some(status)
}

/// The final status of an incarnation whose bring-up ended on a setup fault, ahead of its first turn (EARLY-END):
/// `exit` is the [`Exit::Fault`] of a setup step that refused. The status has the phase `Starting` and no target,
/// whichever sequence acquired the tenure: a restart, a fresh first acquisition or a standby's takeover, behind
/// whose wait it replaces the wait's last `Standby` status in the agent's table once the agent takes it. Its
/// entry holds the role
/// `Owner`, since the run's own sequence acquired the tenure, and no recovery part: this end reads no clock, so
/// it has no reading to date one at. `None` for every other exit.
pub(crate) fn setup_fault_status(key: (&Holder, Shard, Run), exit: &Exit) -> Option<Status> {
    let unobserved = (None, RecoveryPart::UNAVAILABLE);
    matches!(exit, Exit::Fault(_))
        .then(|| early_end(key, (Phase::Starting, exit), None, unobserved))
}

/// The final status of an incarnation whose bring-up held short of `Live` over a root of an unsupported version
/// (EARLY-END): `exit` is [`Exit::Held`] and `metadata` is [`MetadataOutcome::Unsupported`], an outcome under which
/// the owner reports no refused load. The
/// status has the phase the serving duties' publication states for `state`, the owner's authority state
/// (`Recovering` for an authority that stands, `Withdrawn` or `Closing`), the exit label `held` and `target` the
/// `(g, owner, E)` of the tenure the incarnation's own sequence acquired. Its entry holds the role `Owner`, metadata
/// `unsupported` and the recovery part `recovery` reads at `now_us`. `None` for every other end: another exit,
/// every other metadata outcome, a refused load's `Unloadable` among them, whose final status [`held_load_status`]
/// builds, and an authority that serves, which no rise that held short of `Live` reads.
///
/// The label `held` reads the process held to the agent's host-health rule from the turn in which the agent takes
/// this status, where the `Starting` status of the volume's next incarnation has not replaced it in the cell
/// first. Without this status the first status to read so is that `Starting` status, which carries the label of
/// this exit.
pub(super) fn unsupported_status(
    key: (&Holder, Shard, Run),
    exit: &Exit,
    (state, metadata): (State, MetadataOutcome),
    recovery: RecoveryStatus,
    now_us: u64,
) -> Option<Status> {
    matches!(metadata, MetadataOutcome::Unsupported { .. })
        .then(|| root_hold_status(key, exit, (state, Metadata::Unsupported), recovery, now_us))
        .flatten()
}

/// When the volume's guard holds back a first format before `Live`, `held_back_status` reports an EARLY-END
/// status with entry metadata `Metadata::Unformatted`.
pub(super) fn held_back_status(
    key: (&Holder, Shard, Run),
    exit: &Exit,
    state: State,
    recovery: RecoveryStatus,
    now_us: u64,
) -> Option<Status> {
    root_hold_status(key, exit, (state, Metadata::Unformatted), recovery, now_us)
}

pub(super) fn suspended_status(
    key: (&Holder, Shard, Run),
    exit: &Exit,
    (state, withdrawal): (State, Option<Withdrawal>),
    recovery: RecoveryStatus,
    now_us: u64,
) -> Option<Status> {
    if withdrawal != Some(Withdrawal::Suspend) {
        return None;
    }
    let mut status = short_hold_status(key, exit, (state, None), recovery, now_us)?;
    let entry = status.entry.as_mut()?;
    (entry.serving, entry.withdrawal) = (Some(state), withdrawal);
    Some(status)
}

fn root_hold_status(
    key: (&Holder, Shard, Run),
    exit: &Exit,
    (state, metadata): (State, Metadata),
    recovery: RecoveryStatus,
    now_us: u64,
) -> Option<Status> {
    short_hold_status(key, exit, (state, Some(metadata)), recovery, now_us)
}

fn short_hold_status(
    key: (&Holder, Shard, Run),
    exit: &Exit,
    (state, metadata): (State, Option<Metadata>),
    recovery: RecoveryStatus,
    now_us: u64,
) -> Option<Status> {
    let Exit::Held { recovery: target } = *exit else {
        return None;
    };
    let phase = match state {
        State::PreBoundary | State::Recovering => Phase::Recovering,
        State::Withdrawn => Phase::Withdrawn,
        State::Closed => Phase::Closing,
        State::Serving => return None,
    };
    let observed = (metadata, recovery.recovery(now_us));
    Some(early_end(key, (phase, exit), Some(target), observed))
}

/// Publishes `status`, an incarnation's final status, to `cell`, trying up to `tries` times and yielding the thread
/// between tries, since a publication fails only while the agent's caller holds the status's slot for a take. The
/// tries bound the hand-over's work; a take holds a slot for its look at the cell, which copies one status.
///
/// # Errors
///
/// `hand_over` returns `status` when every try failed, for the supervisor that receives the incarnation's end to
/// hand over.
pub fn hand_over(cell: &StatusCell, status: Status, tries: u32) -> Result<(), Box<Status>> {
    retried(tries, || cell.publish(status)).map_err(|()| Box::new(status))
}

/// Calls `publish` until it returns `true`, at most `tries` times, yielding the thread between calls.
pub(super) fn retried(tries: u32, mut publish: impl FnMut() -> bool) -> Result<(), ()> {
    for at in 0..tries {
        if publish() {
            return Ok(());
        }
        if at + 1 < tries {
            std::thread::yield_now();
        }
    }
    Err(())
}

/// `Settling` tracks whether an earlier run's takeover write could account for an observed role change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settling {
    unsettled: bool,
    last: Option<ShardRecord>,
}

impl Settling {
    pub const fn new(unsettled: bool) -> Self {
        Self {
            unsettled,
            last: None,
        }
    }

    pub(super) fn read(&mut self, record: &ShardRecord) {
        if !self.unsettled {
            return;
        }
        let written = (self.last.as_ref())
            .is_some_and(|last| Target::of(last) == Target::of(record) && last != record);
        self.unsettled &= !written;
        self.last = Some(*record);
    }

    pub(super) fn changed(&self) -> Rerun {
        match self.unsettled {
            true => Rerun::RoleUnsettled,
            false => Rerun::RoleChanged,
        }
    }
}

/// A watch that publishes `status` to `cell` on the first call whose reading is at least [`STATUS_US`] after the
/// reported begin, and then on the first call at least [`STATUS_US`] after the last accepted publication. A
/// refusal leaves the publication due.
pub(crate) fn gaining(cell: &StatusCell, status: Status) -> Watch {
    let cell = cell.clone();
    let mut due = None;
    Box::new(move |begun_us, at_us| {
        let due_us = match due {
            Some((begun, due_us)) if begun == begun_us => due_us,
            _ => begun_us.saturating_add(STATUS_US),
        };
        let next_us = match at_us >= due_us && cell.publish(status) {
            true => at_us.saturating_add(STATUS_US),
            false => due_us,
        };
        due = Some((begun_us, next_us));
    })
}

/// The waiting host's publications to its status cell: the status of the last role read that succeeded, the time of
/// that read, and the time of that status's last accepted publication, `None` until the cell accepted it once. A
/// refusal keeps the time of the last accepted publication, which is then [`STATUS_US`] old or more, so the next call
/// retries.
pub(super) struct Publisher<'w> {
    pub(super) cell: &'w StatusCell,
    pub(super) last: Cell<Option<(Status, u64, Option<u64>)>>,
    pub(super) announced: Cell<bool>,
}

impl Publisher<'_> {
    pub(super) fn accepted(&self) -> bool {
        self.announced.get()
    }

    /// Publishes the status of a role read made at `now`.
    pub(super) fn publish(&self, status: Status, now: u64) {
        #[cfg(test)]
        if super::standby_tests::plant() == Some(super::standby_tests::Plant::Silent) {
            return;
        }
        let waiting = |entry: &VolumeEntry| entry.waiting_takeover();
        let status = Status {
            sampled_us: status
                .entry
                .as_ref()
                .filter(|&entry| waiting(entry))
                .map(|_| now),
            ..status
        };
        let published = self.cell.publish(status).then_some(now);
        self.announced
            .set(self.announced.get() || published.is_some());
        self.last.set(Some((status, now, published)));
    }

    /// Publishes the last read's status again at `now` when the cell has yet to accept it or its last accepted
    /// publication is [`STATUS_US`] old, while that read is less than [`STALE_US`] old. A read that old is published
    /// no more, and the agent's staleness bound retires its last copy until the next role read succeeds.
    pub(super) fn again(&self, now: u64) {
        #[cfg(test)]
        if super::standby_tests::plant() == Some(super::standby_tests::Plant::Unrepeated) {
            return;
        }
        let Some((status, read_at, published)) = self.last.get() else {
            return;
        };
        let due = published.is_none_or(|at| now.saturating_sub(at) >= STATUS_US);
        if due && now.saturating_sub(read_at) < STALE_US {
            let taken = self.cell.publish(status);
            self.announced.set(self.announced.get() || taken);
            let published = taken.then_some(now).or(published);
            self.last.set(Some((status, read_at, published)));
        }
    }
}

/// The serving authority and coverage fencing a restart or a takeover reached, and whether it reached them through
/// the restart's lineage arm ([`Restarted::lineage`]). `enrolled` is the read a single-reach sequence returned for
/// the label writes. A restart or a takeover takes `named` from [`Restarted::read`]; a fresh acquisition sets
/// `named` to `None`.
struct Taken {
    authority: ServingAuthority,
    fencing: Fencing,
    lineage: bool,
    enrolled: Option<Enrollment>,
    named: Option<Read<ShardRecord>>,
}

pub(crate) fn enrolled(authority: ServingAuthority, read: &Read<ShardRecord>) -> ServingAuthority {
    authority.labeled(labeled(read.value()))
}

/// The label state an open decides on for `record`: `Shared` for a record of shared reach, else the record's label.
pub(crate) fn labeled(record: &ShardRecord) -> Labeled {
    match (record.reach, record.label) {
        (Reach::Shared, _) => Labeled::Shared,
        (Reach::Instance | Reach::Attached, None) => Labeled::Unlabeled,
        (Reach::Instance | Reach::Attached, Some(Label { state, id })) => match state {
            LabelState::Pending => Labeled::Pending(id),
            LabelState::Committed => Labeled::Committed(id),
        },
    }
}

fn serving(
    inputs: &Inputs,
    clock: Box<dyn ServingClock>,
    restarted: restart::Restarted,
    since: Option<Option<u64>>,
) -> Taken {
    let lineage = restarted.lineage();
    let displaced = restarted.displaced();
    let named = Some(restarted.read().clone());
    let (authority, fencing) = ServingAuthority::restarted(inputs.bounds(), clock, restarted);
    // WINDOW-WAIT: the tenure answers only behind the window of the host its sequence displaced.
    let authority = match displaced {
        true => authority.displacing(since.flatten()),
        false => authority,
    };
    Taken {
        authority,
        fencing,
        lineage,
        enrolled: None,
        named,
    }
}

/// WINDOW-WAIT (`storage::volume::fence`): a sequence's device with the tenure's serving clock behind it. `since`
/// keeps what `read` returned directly behind the `Ok` of the sequence's last preempt, the self preempt included,
/// and `None` while no preempt returned `Ok`: the attach gate counts the wait of a tenure that displaced another
/// host from that reading. `read` runs inside the sequence's unwind boundary.
pub(super) struct Timed<'t, F> {
    device: &'t mut F,
    read: &'t dyn Fn() -> Option<u64>,
    pub(super) since: Option<Option<u64>>,
}

impl<'t, F> Timed<'t, F> {
    pub(super) fn over(device: &'t mut F, read: &'t dyn Fn() -> Option<u64>) -> Self {
        Self {
            device,
            read,
            since: None,
        }
    }

    fn preempted(&mut self, done: Result<(), restart::Failed>) -> Result<(), restart::Failed> {
        if done.is_ok() {
            self.since = Some((self.read)());
        }
        done
    }
}

impl<F: restart::Device> restart::Device for Timed<'_, F> {
    fn start(&mut self) -> Result<(), restart::Driver> {
        self.device.start()
    }

    fn ready(&mut self) -> Result<(), restart::Failed> {
        self.device.ready()
    }

    fn set_host_id(
        &mut self,
        exhid: crate::failover::identity::Exhid,
    ) -> Result<(), restart::Failed> {
        self.device.set_host_id(exhid)
    }

    fn report(&mut self) -> Result<Vec<u8>, restart::Failed> {
        self.device.report()
    }

    fn preempt(&mut self, preempt: crate::storage::SelfPreempt) -> Result<(), restart::Failed> {
        let done = self.device.preempt(preempt);
        self.preempted(done)
    }

    fn register(&mut self, own: crate::failover::evidence::Pair) -> Result<(), restart::Failed> {
        self.device.register(own)
    }

    fn preempt_lineage(
        &mut self,
        preempt: crate::storage::LineagePreempt,
    ) -> Result<(), restart::Failed> {
        let done = self.device.preempt_lineage(preempt);
        self.preempted(done)
    }
}

impl<F: crate::failover::takeover::Device> crate::failover::takeover::Device for Timed<'_, F> {
    fn start(&mut self) -> Result<(), restart::Driver> {
        self.device.start()
    }

    fn ready(&mut self) -> Result<(), restart::Failed> {
        self.device.ready()
    }

    fn set_host_id(
        &mut self,
        exhid: crate::failover::identity::Exhid,
    ) -> Result<(), restart::Failed> {
        self.device.set_host_id(exhid)
    }

    fn report(&mut self) -> Result<Vec<u8>, restart::Failed> {
        self.device.report()
    }

    fn register(&mut self, own: crate::failover::evidence::Pair) -> Result<(), restart::Failed> {
        self.device.register(own)
    }

    fn preempt(&mut self, preempt: crate::storage::LineagePreempt) -> Result<(), restart::Failed> {
        let done = self.device.preempt(preempt);
        self.preempted(done)
    }
}

fn activated_by(
    inputs: &Inputs,
    clock: Box<dyn ServingClock>,
    activated: fresh::Activated,
) -> Taken {
    let (authority, fencing) = ServingAuthority::activated(inputs.bounds(), clock, activated);
    // WINDOW-WAIT: a first acquisition of generation 2 or later stands behind a flip, whose displaced owner can
    // still answer inside its window. Its Acquire preempts nobody, so the gate counts from its own reading.
    let authority = match authority.session().generation().get() > 1 {
        true => authority.displacing(None),
        false => authority,
    };
    Taken {
        authority,
        fencing,
        lineage: false,
        enrolled: None,
        named: None,
    }
}

fn fresh_end(refused: &fresh::Refused, shard: Shard, volume: VolumeId) -> Unacquired {
    let class = RecoveryRefusal::from(refused);
    let cause = Cause::Fresh(refused.check.clone());
    (fresh_exit(refused, shard, volume), Some((class, cause)))
}

/// How a coverage refusal ends either sequence's incarnation.
enum Coverage {
    /// A page holds a later tenure's fence: the tenure is deposed.
    Deposed,
    /// The refusal recurs on every rerun over the same record and pages. A rerun whose refusal stands behind its
    /// bump would take another `E` each time.
    Parks,
    /// The sequence's own split decides.
    Sequence,
}

/// The class of a coverage refusal. A fence that is no activated session shows no later tenure, and parks with the
/// damaged pages: a page whose record or entries fail the fencing checks, a page the store holds no record of, and a
/// `C_page` below the encoded empty page. A page stored in format 1 that the tenure's placement would give another
/// meaning parks with them: the stored page stands until the shard is made again.
fn coverage(refused: &FenceRefused) -> Coverage {
    match refused {
        FenceRefused::Fence(Withdraw::NewerFence { fence, .. })
            if Session::is_activated(*fence) =>
        {
            Coverage::Deposed
        }
        FenceRefused::Fence(
            Withdraw::NewerFence { .. }
            | Withdraw::Malformed { .. }
            | Withdraw::Placement { .. }
            | Withdraw::Store(StoreError::Codec(_) | StoreError::Absent),
        )
        | FenceRefused::Fencing(FencingRefusal::PageCap) => Coverage::Parks,
        FenceRefused::Fence(Withdraw::Store(_) | Withdraw::NoPage { .. } | Withdraw::Unpaired)
        | FenceRefused::Fencing(FencingRefusal::Shard | FencingRefusal::Generation)
        | FenceRefused::Unresolved { .. } => Coverage::Sequence,
    }
}

/// The one [`Exit`] of a refused restart:
///
/// - a deposition, and a coverage page a later tenure fenced, end `Deposed`;
/// - a failed record read, a step-1 record of the fresh path and an unreadable host-local record rerun as
///   `Rerun(Records)`: the sequence issued no device command after any of them, and it reads the host-local record
///   at step 2, before its first device command and its bump;
/// - `Unheld` and the coverage refusals that recur on every rerun park as `Refused`, overriding the sequence's hold;
/// - every other refusal follows the sequence's own split: a flip request parks as `Retire`, a hold ends `Held` at
///   its recovery target, and a refusal with neither parks as `Refused`.
pub(super) fn restart_exit(refused: &restart::Refused) -> Exit {
    let parked = |check: &Check| Exit::Refused(Refusal::Restart(check.clone()));
    match &refused.check {
        Check::Deposed => Exit::Deposed,
        Check::Records(_) | Check::Fresh | Check::Reach(_) | Check::Local(Local::Unreadable) => {
            Exit::Rerun(Rerun::Records)
        }
        check @ Check::Unheld => parked(check),
        check @ Check::Coverage(fence) => match coverage(fence) {
            Coverage::Deposed => Exit::Deposed,
            Coverage::Parks => parked(check),
            Coverage::Sequence => split(refused),
        },
        _ => split(refused),
    }
}

/// The restart's own split of `refused`: a flip request parks as `Retire`, a hold ends `Held`, and a refusal with
/// neither parks as `Refused`.
fn split(refused: &restart::Refused) -> Exit {
    match (refused.flip, refused.recovery) {
        (Some(target), _) => Exit::Retire(target),
        (None, Some(recovery)) => Exit::Held { recovery },
        (None, None) => Exit::Refused(Refusal::Restart(refused.check.clone())),
    }
}

/// The one [`Exit`] of a refused fresh first acquisition. A refusal with a retirement request parks as `Retire`.
/// Otherwise a refusal whose retention failed takes the exit of the refusal it wraps, through every wrapper,
/// and `Refused` keeps the whole outer check:
///
/// - a deposing or superseding record, and a coverage page a later tenure fenced, end `Deposed`;
/// - a failed record read and a step-1 record of the restart rerun as `Rerun(Records)`;
/// - the coverage refusals that recur on every rerun park as `Refused`. A `PageCap` refusal in the pre-bump record
///   checks parks as `Refused`.
pub(super) fn fresh_exit(refused: &fresh::Refused, shard: Shard, volume: VolumeId) -> Exit {
    if let Some(retirement) = refused.retirement(shard, volume) {
        return Exit::Retire(retirement.target);
    }
    fresh_class(&refused.check, &refused.check)
}

/// The exit of the fresh refusal `outer` by the class of `check`, the check it wraps.
fn fresh_class(check: &fresh::Check, outer: &fresh::Check) -> Exit {
    use fresh::Check as F;
    let fenced = |fence: FenceRefused| match coverage(&fence) {
        Coverage::Deposed => Exit::Deposed,
        Coverage::Parks => Exit::Refused(Refusal::Fresh(outer.clone())),
        Coverage::Sequence => Exit::Rerun(Rerun::Unactivated),
    };
    match check {
        F::Retention { original, .. } => fresh_class(original, outer),
        F::Deposed | F::Superseded => Exit::Deposed,
        F::Records(_) | F::Restart | F::Reach(_) => Exit::Rerun(Rerun::Records),
        F::PastLimit(_) => Exit::Refused(Refusal::Fresh(outer.clone())),
        F::Fence(withdraw) => fenced(FenceRefused::Fence(*withdraw)),
        F::Fencing(refusal) => fenced(FenceRefused::Fencing(*refusal)),
        // The page cap the record checks refused is the fence's `PageCap` ahead of the bump, and parks as it does.
        F::PageCap => fenced(FenceRefused::Fencing(FencingRefusal::PageCap)),
        F::UnresolvedPage { page } => fenced(FenceRefused::Unresolved { page: *page }),
        F::Unobserved
        | F::Volume(_)
        | F::Origin
        | F::Exhausted(_)
        | F::Persist(_)
        | F::EnrollWrite(_)
        | F::EnrollRefused(_)
        | F::Bump(_)
        | F::Local(_)
        | F::HostId(_)
        | F::Register(_)
        | F::Acquire(_)
        | F::Report(_)
        | F::NotSole(_)
        | F::Write(_)
        | F::Read(_)
        | F::Activation(_)
        | F::Confirm(_)
        | F::Named => Exit::Rerun(Rerun::Unactivated),
    }
}

/// A sequence that acquired no tenure: its one exit and, for a refusal of its own, the refusal's class with its
/// typed cause.
type Unacquired = (Exit, Option<(RecoveryRefusal, Cause)>);

/// [`single_exit`] with the single-reach check as the refusal's cause.
fn single_cause(refused: &single_reach::Refused, role: Role) -> Unacquired {
    let (exit, refusal) = single_exit(refused, role);
    let cause = Cause::Open(OpenReason::SingleReach(refused.check.clone()));
    (exit, refusal.map(|class| (class, cause)))
}

pub(crate) fn single_exit(
    refused: &single_reach::Refused,
    role: Role,
) -> (Exit, Option<RecoveryRefusal>) {
    use single_reach::SingleReachCheck as C;
    let bumped = refused.recovery.is_some_and(|target| target.attempts > 0);
    let parked = || Exit::Refused(Refusal::SingleReach(refused.check.clone()));
    let rerun = match (role, refused.recovery) {
        (Role::Restart, Some(recovery)) => Exit::Held { recovery },
        _ => Exit::Rerun(Rerun::Unactivated),
    };
    let exit = match &refused.check {
        C::Reread(StoreError::Unavailable | StoreError::Unknown) => rerun,
        C::Persist(AdmissionError::Retained) => parked(),
        C::Deposed | C::Superseded => Exit::Deposed,
        C::Records(_) | C::Reach(_) | C::Fresh | C::Restart | C::Local(Local::Unreadable) => {
            Exit::Rerun(Rerun::Records)
        }
        C::Coverage(fence) => match coverage(fence) {
            Coverage::Deposed => Exit::Deposed,
            Coverage::Parks => parked(),
            Coverage::Sequence => rerun,
        },
        C::Volume(_)
        | C::PastLimit(_)
        | C::Window(_)
        | C::Exhausted(_)
        | C::SuffixOnly
        | C::Origin
        | C::Local(_)
        | C::EnrollRefused(_)
        | C::Reread(_)
        | C::Unsupplied
        | C::Attach(crate::storage::SpdkAttachError::Config)
        | C::Named
        | C::Unconfirmed => parked(),
        C::AttachPending
        | C::Persist(_)
        | C::EnrollWrite(_)
        | C::Driver(_)
        | C::Attach(_)
        | C::Ready(_)
        | C::Statement(_)
        | C::Mapped(_)
        | C::Bump(_)
        | C::Mint
        | C::Confirm(_)
        | C::Hold(_)
        | C::Release(_) => rerun,
    };
    let next = match (&exit, &refused.check) {
        (Exit::Held { .. }, _) => RecoveryNext::Hold,
        (_, C::Restart) => RecoveryNext::Restart,
        (Exit::Rerun(Rerun::Unactivated), _) if bumped => RecoveryNext::Restart,
        _ => RecoveryNext::Stop,
    };
    let refusal = RecoveryRefusal::of_single_reach(refused, next);
    (exit, Some(refusal))
}

#[cfg(test)]
thread_local! {
    pub(crate) static NO_RETRY: Cell<bool> = const { Cell::new(false) };
}

#[cfg(test)]
pub(crate) struct NoRetry;

#[cfg(test)]
impl NoRetry {
    pub(crate) fn set() -> Self {
        NO_RETRY.with(|planted| planted.set(true));
        Self
    }
}

#[cfg(test)]
impl Drop for NoRetry {
    fn drop(&mut self) {
        NO_RETRY.with(|planted| planted.set(false));
    }
}
