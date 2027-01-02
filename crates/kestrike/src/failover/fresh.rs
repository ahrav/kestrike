//! Fresh acquisition brings a new owner to the fencing boundary (FB) on the pre-attached spare a flip made its shard's
//! active volume, then activates the tenure there. `Fresh::run` orders its effects in this sequence and refuses at
//! the first failed check: the record and listing checks, which end with the fencing's own judgment of the shard
//! record's page cap (`Fencing::page_bytes`); the local record and the enrollment of its pair in the volume record,
//! both durable before the `E: 0 -> 1` compare-and-swap, which must succeed with an acknowledgment; the host ID,
//! Register, type-2 Acquire and the fresh Report, from which `Fenced::fresh` builds the FB value; the look at the
//! volume's root slots and signature places under that value ([`Device::look`]); the activation
//! record's write and read-back at its unit; the Confirm of the tenure's `(g, owner, E)` on a shard record whose
//! `checkpoint` is `None`, first conditioned on the bump's committed version, so a record unchanged since the bump
//! confirms on that first write; and the fence of every coverage page.
//! The tenure starts with an empty index and serves misses until `Fencing::coverage`
//! answers, so every FILL follows the fence of every page.
//!
//! Invariants:
//!
//! - RecordsBeforeDevice: no device command precedes the record checks of [`poll::fresh`], the provisioning-path
//!   origin and lineage none, and the acknowledged bump, so a host that no longer owns the volume, or a spare the
//!   records or the listing retire, receives nothing from it. The one device work a caller may do ahead of them is
//!   the withheld attach of its own stage (the WITHHELD invariant of `storage::device::spdk::withheld`), which
//!   resets and connects this host's own controller, with no host identifier, no reservation command and no read
//!   or write: where a caller made one, this host's own controller may have been reset and connected ahead of a
//!   refusal. At `E > 0` the volume belongs to the restart sequence.
//! - NoWriteBeforeFB: `Fresh::run` passes the FB value from its own fresh Report to [`Device::look`],
//!   [`Device::write`] and [`Device::read`].
//! - NoEpochReuse: the session comes only from the acknowledged success of the path's own bump.
//! - FreshIsEmpty, attachment scope: the path continues only on a listing of exactly the own attachment, the
//!   listing premise of [`poll::fresh`].
//! - Every refusal issues no later device command. A refusal on records that name this host and this volume active
//!   at `E = 0` requests the flip naming the read `(g, owner, E)`, or `(g, owner, 1)` once the own bump committed and
//!   the client reported the commit. Under an operator's release, the reconciler serves the flip request with
//!   `Reconciler::flip_for`. These
//!   refusals request nothing: a read that returned no value or shows another owner, another active volume or
//!   `E > 0`; a bump that failed its version condition, after which the next start rereads the stored record; a
//!   deposing or controller-event status on the activation command; a Confirm whose write or intervening reread ends
//!   unavailable or unknown, in `StoreError::Refused(_)` or in [`StoreError::Log`]; a shard record superseded before
//!   Confirm; every refusal of the
//!   coverage fence, whose record and pages a replacement volume reads unchanged, and for the same reason a page cap
//!   below the encoded empty page, which the record checks refuse ([`Check::PageCap`]) before the local record, the
//!   enrollment and the bump, where the fence would refuse it behind them and every device command; a failed or
//!   unacknowledged
//!   enrollment write ([`Check::EnrollWrite`]); a listing whose sole discrepancy is the omission of this host's
//!   attachment ([`Check::Unobserved`]), which keeps the volume; and an
//!   activation read-back that decodes another volume's or tenure's record or damage ([`Check::Activation`]).
//!   When a bump returns [`Refusal::Unsent`], [`Refused::flip`] is `None`.
//!   Once the bump committed, this sequence leaves `E = 1` on every refusal, so the next start takes the restart
//!   sequence while the record stays as the bump wrote it. Two refusals show another writer moved the record, and
//!   the next start's role read decides there: [`Check::Superseded`], by the Confirm reread, and a
//!   [`Check::Fence`] of a coverage page that a later tenure's session fenced ([`Session::is_activated`]). An
//!   unacknowledged enrollment write precedes the bump and leaves `E = 0`, so the next start reruns the fresh path.
//! - ENROLL-BEFORE-REGISTER: the local record is durable, then the acknowledged volume-record write enrolls its pair
//!   for this host's attach, then the bump, then Register. A pair the volume record refuses requests the empty
//!   spare's flip, and an enrollment write without an acknowledgment requests nothing; a rerun finds the enrolled
//!   pair or writes it.
//! - KEY-PER-ATTACH: `Fresh::run` passes [`LocalRecords::persist`] the one key the volume record admits for this
//!   host's live attach, the key of the pair already recorded for it or else [`VolumeRecord::attach_key`]. On a key
//!   mismatch, `persist` returns an error before `Fresh::run` writes to the local record, the volume record or the
//!   device.
//! - RetainedRefusal: a refusal from the activation write onward that requests a flip calls
//!   [`LocalRecords::retain_refusal`], so the next restart refuses at its local-record step with `Local::Retained` and
//!   requests the flip. A refusal on an unknown bump outcome calls `retain_refusal` before `Fresh::run` returns.
//!   A resume's turn-down of a volume record that it read again under another layout calls it as well, ahead of
//!   the look at the volume (LAYOUT-ADMITTED in `failover::restart`).
//!   Every other end of a run, the end of its process included, writes no retention. A failed retention refuses with
//!   [`Check::Retention`] and removes the local record, so that restart refuses with `Local::Absent`; when the removal
//!   also fails, restart runs on the volume behind the refusal, a failed medium command where the activation write
//!   refused. Later fresh and restart starts of a retained attachment refuse at or before their local-record step,
//!   preserving the request's target. A rerun at `E = 0` stopped by a retained refusal requests the recovery target of
//!   the unknown bump that caused the retention.
//! - ACTIVATION-INERT: the activation unit carries no authority. The acknowledged bump and the fresh Report are the
//!   tenure's authority, so a delayed write of a predecessor's activation record, or a torn activation unit, refuses
//!   this attempt with no flip: `E = 1` sends the next start to the restart sequence on the same volume, and no
//!   activation-unit content causes volume replacement.
//! - OWNER-FENCED-BEFORE-STANDBY: `Fresh::run` fences its coverage pages only after `Fenced::fresh` accepts the fresh Report.
//!   [`Reconciler::record_standby`](crate::failover::reconcile::Reconciler::record_standby) and
//!   [`enroll_standby`](crate::failover::reconcile::enroll_standby) check page 0 for a fence of the shard record's
//!   generation, so a standby registers only after that Report.
//! - CONFIRM-JUDGED: the acquisition confirms, and fences the pages of, only a record that
//!   [`Record::succeeds`] admits as a successor of the record its own bump committed, with the committed standby
//!   in the place of a standby that the read names (`restart::succeeds_own`): the reconciler's designation names
//!   one under an unchanged `(g, owner, E)`. The Confirm's first write is conditioned on the bumped version and
//!   writes the bumped value, so it holds by itself. Where that condition is lost the Confirm reads the record,
//!   and behind its checks of the tenure, the active volume and the named checkpoint it holds the read record to
//!   the bumped one. A record with another page count or page cap, or with a suffix beside no checkpoint, refuses
//!   [`Check::Confirm`] of `StoreError::Successor`, requests the flip of the own tenure and retains the refusal
//!   (RetainedRefusal), as each other store answer of the Confirm that `confirm_flips` names does. One at the own
//!   tenure with another reach, label or binding refuses [`Check::Superseded`] with no flip and no marker. No
//!   page is fenced. A shard record keeps its page count and its page cap from
//!   creation, and a key's page follows from the count, so a coverage sized from another count leaves
//!   acknowledged invalidations outside it (PAGE-COUNT in `storage::cache::coverage`). The resume shares the
//!   Confirm. A flip carries the page count and the page cap to the spare's generation as the record reads
//!   (`flip::flipped`), so the request is one to serve only over a shard record and a volume record that are
//!   shown to be the committed ones or are repaired: `Reconciler::flip_for` serves it under an operator's
//!   release alone, and the retirement runbook holds it at no exit until then. What the marker holds: each
//!   later start of this attachment refuses at or before its local-record step while the local record stands,
//!   a restart with `Local::Retained` and the flip of the same tenure, ahead of its step 1's answer to a suffix
//!   beside no checkpoint, so none completes on the refused record. What it does not hold: a start of another
//!   attachment or host, which reads the record as it stands, and a restart over a record whose cut or suffix
//!   end lies past the journal's limit, which parks ahead of its local record.

use crate::failover::attachments::ControlPlane;
use crate::failover::bounds::Bounds;
use crate::failover::evidence::{NotSole, Pair, Registrant};
use crate::failover::identity::{Exhid, Key as ReservationKey};
use crate::failover::poll::{self, Holder, Reads, Verdict};
use crate::failover::record::LocalRecord;
use crate::failover::records::{
    CreationSource, Enrollment, Layout, Lineage, PastLimit, Reach, Record, ShardRecord,
    SuccessorRule, VolumeId, VolumeRecord,
};
pub use crate::failover::restart::FENCE_ROUNDS;
use crate::failover::restart::{
    Failed, Kept, Local, bump_target, enrolled, exhausted, parse, succeeds_own,
};
use crate::failover::retire::{Retirement, Role, Target, Trigger};
use crate::failover::single_reach::other_instance;
use crate::net::ownership::Shard;
use crate::storage::activation::{Action, ActivationStep, Command, Fault, RECORD_LEN};
use crate::storage::page_coverage::{FenceRefused, Fencing, FencingRefusal, Withdraw};
use crate::storage::store::{Bumped, Client, Key, Read, Refusal, Store, StoreError, WatermarkLog};
use crate::storage::{
    ControllerEvent, Crc32c, DeviceStatus, Fenced, ReservationLimits, Session, SessionRefusal,
    Unwritten,
};

use crate::failover::admission::AdmissionError;

/// First-bump settlement reads the shard record at most `SETTLE_ROUNDS` times.
pub const SETTLE_ROUNDS: usize = 10;

/// The pause, in microseconds, ahead of each settling read after the first.
pub const SETTLE_WAIT_US: u64 = 2_000_000;

/// First-bump settlement starts a later round, and sends a bump, only while less than `SETTLE_SPAN_US` microseconds
/// have passed since it began. An in-flight call can finish after that limit. The limit applies only when the initial
/// [`Client::pause`] call and the one before that round or bump both return timestamps.
pub const SETTLE_SPAN_US: u64 = 20_000_000;

/// Device completions preserve their raw failure status. `Ok` acknowledges the step's completion; Report
/// supplies the complete extended report used to establish the fencing boundary.
pub trait Device {
    fn set_host_id(&mut self, exhid: Exhid) -> Result<(), Failed>;

    fn register(&mut self, own: Pair) -> Result<(), Failed>;

    fn acquire(&mut self, own: Pair) -> Result<(), Failed>;

    fn report(&mut self) -> Result<Vec<u8>, Failed>;

    /// Reads the volume's root slots and signature places under `fenced`. `Some` ends the acquisition before its
    /// activation write.
    fn look(
        &mut self,
        fenced: &Fenced,
        units: u64,
        session: &Session,
    ) -> Result<Option<Unwritten>, Failed>;

    fn write(&mut self, fenced: &Fenced, unit: u64, bytes: &[u8; RECORD_LEN])
    -> Result<(), Failed>;

    fn read(&mut self, fenced: &Fenced, unit: u64) -> Result<Vec<u8>, Failed>;
}

/// The fresh path's local-record effects on the host's state directory.
pub trait LocalRecords {
    /// Durably writes the local record for the holder's attachment under `key` at the shard record's attempt counter
    /// `attempt`. `Fresh::run` increments `E` only after `persist` succeeds. `key` is the one key the volume record
    /// admits for the holder's live attach: the key of the pair already recorded for it, or else
    /// [`VolumeRecord::attach_key`] (KEY-PER-ATTACH). An implementation returns [`AdmissionError::Key`], before any
    /// write, when the record it would write or keep carries another full key than `key`. If the attachment has a
    /// retained refusal, `persist` returns [`AdmissionError::Retained`] before any write.
    fn persist(
        &mut self,
        holder: &Holder,
        attempt: u32,
        key: ReservationKey,
    ) -> Result<LocalRecord, AdmissionError>;

    /// Durably records that `record`'s binding and key incarnation are excluded from fresh persistence and from the
    /// restart local-record read. `record` is the one
    /// `persist` returned. When the exclusion cannot be recorded, the implementation removes the local record so that
    /// restart refuses at its local-record step; `retain_refusal` returns the recording error, or `DurableWrite`
    /// when that removal also fails.
    fn retain_refusal(&mut self, record: &LocalRecord) -> Result<(), AdmissionError>;
}

/// The first failed protocol check, including store, binding, device and post-boundary validation failures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Check {
    Records(StoreError),
    Unobserved,
    Deposed,
    Restart,
    /// The step-1 shard record names this reach, which the single-reach fresh sequence serves; the refusal requests no
    /// flip and comes before any write.
    Reach(Reach),
    PastLimit(PastLimit),
    Volume(Trigger),
    Origin,
    Exhausted(SessionRefusal),
    /// The record checks: the shard record's `C_page` lies below the encoded empty page, by the judgment the fence
    /// makes of it (`Fencing::page_bytes`). The refusal precedes the local record, the enrollment, the bump and
    /// every device command, requests no flip and leaves `E = 0`. [`Check::Fencing`] is the fence's own refusal
    /// behind the bump; the two stay apart because a refusal's phase tells the bump's state.
    PageCap,
    Persist(AdmissionError),
    /// The enrollment write of the volume record failed or returned no acknowledgment.
    EnrollWrite(StoreError),
    /// The volume record refuses the local record's pair.
    EnrollRefused(Enrollment),
    Bump(StoreError),
    Local(Local),
    HostId(Failed),
    Register(Failed),
    Acquire(Failed),
    Report(Failed),
    NotSole(NotSole),
    Write(Failed),
    /// The activation read-back completed with a deposing or controller-event status; any other failed read-back
    /// counts as a torn read of the step. A failed root slot read of [`Device::look`] carries its status here.
    Read(Failed),
    /// The activation read-back decoded another volume's or tenure's record, or damage; the activation unit carries
    /// no authority, so the refusal requests no flip (ACTIVATION-INERT).
    ///
    /// [`Fault::Held`] carries what [`Device::look`] returned before the activation write.
    Activation(Fault),
    /// A store answer of the Confirm or of the closing write. The Confirm's read also refuses so, with
    /// `StoreError::Successor`, a record at the own tenure that breaks a successor rule other than the tenure's
    /// against the record the bump committed (CONFIRM-JUDGED), and the resume's reread of the volume record a
    /// record of another layout than its admission read (LAYOUT-ADMITTED in `failover::restart`). Each requests
    /// the flip of the own tenure and is retained, and neither fences a page.
    Confirm(StoreError),
    /// The shard record names another `(g, owner, E)` or another active volume, or at the Confirm's read the own
    /// tenure with another reach, label or binding than the bump committed (CONFIRM-JUDGED).
    Superseded,
    /// The shard record names a checkpoint.
    Named,
    Fencing(FencingRefusal),
    Fence(Withdraw),
    /// Page `page` remains unfenced when `Fencing::fenced` ends, or `page` is the record's page count and the key
    /// one past the count returned no value inside the fence's bounds (PAGE-COUNT in `storage::cache::coverage`).
    UnresolvedPage {
        page: u16,
    },
    /// [`LocalRecords::retain_refusal`] failed with `error` for the refusal of `original`: a bump of unknown
    /// outcome, or a check from the activation write onward that requests a flip. `Fresh::run` returns
    /// [`Check::Retention`] with the flip from `original`.
    Retention {
        original: Box<Check>,
        error: AdmissionError,
    },
}

/// The span of the sequence a refusal falls in: before any device command, between the first command and FB, and
/// after FB.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    BeforeCommands,
    BeforeFb,
    AfterFb,
}

impl Check {
    /// For a refusal without a flip request, `true` selects a same-host restart: the check is [`Check::Restart`], or
    /// it follows the path's acknowledged bump with the shard record as the bump wrote it. [`Fresh::run`] bumps
    /// before its first device command, so each check outside `Phase::BeforeCommands` follows the bump, and a
    /// [`Check::Retention`] follows it when its original does. Two checks, each alone or as a retention's original,
    /// read `false` because they show a later tenure, so the next start's role read selects the sequence: a
    /// [`Check::Superseded`], whose Confirm reread showed the shard record naming another `(g, owner, E)` or another
    /// active volume, and a [`Check::Fence`] of a page whose newer fence is an activated session
    /// ([`Session::is_activated`]), which only a later tenure writes. Every other refusal of the coverage fence, a
    /// newer fence that is no activated session included, leaves the record as the bump wrote it and reads `true`. A
    /// [`Check::Bump`] reads `false`, and so does a [`Check::PageCap`], which the record checks refuse ahead of the
    /// bump. [`Refused::flip`] is `None` for [`Refusal::Unsent`] and for a
    /// failed version condition. The phase marks the bump because the first device command is the next point of
    /// refusal after it.
    pub(crate) fn restarts(&self) -> bool {
        matches!(self, Check::Restart)
            || (self.phase() != Phase::BeforeCommands && !self.shows_successor())
    }

    fn shows_successor(&self) -> bool {
        match self {
            Check::Retention { original, .. } => original.shows_successor(),
            Check::Fence(Withdraw::NewerFence { fence, .. }) => Session::is_activated(*fence),
            check => matches!(check, Check::Superseded),
        }
    }

    fn phase(&self) -> Phase {
        match self {
            Check::Records(_)
            | Check::Unobserved
            | Check::Deposed
            | Check::Restart
            | Check::Reach(_)
            | Check::PastLimit(_)
            | Check::Volume(_)
            | Check::Origin
            | Check::Exhausted(_)
            | Check::PageCap
            | Check::Persist(_)
            | Check::EnrollWrite(_)
            | Check::EnrollRefused(_)
            | Check::Bump(_)
            | Check::Local(_) => Phase::BeforeCommands,
            Check::HostId(_)
            | Check::Register(_)
            | Check::Acquire(_)
            | Check::Report(_)
            | Check::NotSole(_) => Phase::BeforeFb,
            Check::Write(_)
            | Check::Read(_)
            | Check::Activation(_)
            | Check::Confirm(_)
            | Check::Superseded
            | Check::Named
            | Check::Fencing(_)
            | Check::Fence(_)
            | Check::UnresolvedPage { .. } => Phase::AfterFb,
            Check::Retention { original, .. } => original.phase(),
        }
    }
}

/// A refused activation identifies the failed check and the requested flip's `(g, owner, E)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub check: Check,
    pub flip: Option<Target>,
}

impl Refused {
    /// A recovering request accounts for a bump that may still commit after an unknown outcome, including the bump
    /// behind a refusal retained when `flip.attempts == 0`. A [`Check::Retention`] requests the exact target.
    /// The request names `shard`, the shard of the sequence that refused, as its issuing shard.
    pub fn retirement(&self, shard: Shard, volume: VolumeId) -> Option<Retirement> {
        let trigger = match &self.check {
            Check::Volume(trigger) => trigger.clone(),
            Check::NotSole(refusal) if refusal.observed() => Trigger::Report(*refusal),
            _ => Trigger::Activation,
        };
        let flip = self.flip?;
        match self.check {
            Check::Bump(StoreError::Unknown) => {
                Retirement::recovering(shard, volume, flip, trigger)
            }
            Check::Persist(AdmissionError::Retained) if flip.attempts == 0 => {
                Retirement::recovering(shard, volume, flip, trigger)
            }
            _ => Retirement::new(shard, volume, Role::Active, flip, trigger),
        }
    }
}

/// The activated session, the fencing-boundary value its sequence minted, the fully fenced inherited coverage, the
/// recorded pairs of the enrollment's volume record, which seed the serving authority's admitted set, and that
/// record's layout, which the tenure's attach binds. A shared-reach activation mints the value from its own Report,
/// and a single-reach activation from the attached driver's single-reach statement, behind its acknowledged bump.
#[derive(Debug)]
pub struct Activated {
    pub(super) session: Session,
    pub(super) fenced: Fenced,
    pub(super) fencing: Fencing,
    pub(super) recorded: Vec<Pair>,
    /// The subset of `recorded` that the enrollment's volume record associates with an ended attach.
    pub(super) ended: Vec<Pair>,
    /// The number of the attach entry for which the enrollment's volume record enrolls the own pair.
    pub(super) attach: Option<u32>,
    /// The layout of the enrollment's volume record, which the record checks judged by `Layout::check_floor`. A
    /// checkpoint unit and a suffix block of the tenure take their address from it alone.
    pub(super) layout: Layout,
}

impl Activated {
    fn of(
        session: Session,
        fenced: Fenced,
        fencing: Fencing,
        volume: &VolumeRecord,
        host: crate::failover::records::Host,
    ) -> Self {
        Self {
            recorded: volume.recorded_pairs(),
            ended: volume.ended_attach_pairs().copied().collect(),
            attach: volume.pinned_attach(host, fenced.own()),
            layout: volume.layout,
            session,
            fenced,
            fencing,
        }
    }

    pub fn session(&self) -> &Session {
        &self.session
    }

    pub fn fencing(&self) -> &Fencing {
        &self.fencing
    }

    /// The number of the attach entry for which the enrollment's volume record enrolls the own pair, the entry the
    /// serving poll judges the own pair's provenance by.
    pub(crate) fn attach(&self) -> Option<u32> {
        self.attach
    }

    /// The layout of the enrollment's volume record, which the tenure's attach binds.
    #[cfg(test)]
    pub(crate) fn layout(&self) -> Layout {
        self.layout
    }

    /// The session, the fencing-boundary value, the fencing, the recorded pairs with those of ended attaches, and
    /// the volume record's layout.
    pub(crate) fn into_parts(self) -> Parts {
        Parts {
            session: self.session,
            fenced: self.fenced,
            fencing: self.fencing,
            recorded: self.recorded,
            ended: self.ended,
            layout: self.layout,
        }
    }
}

pub(crate) struct Parts {
    pub(crate) session: Session,
    pub(crate) fenced: Fenced,
    pub(crate) fencing: Fencing,
    pub(crate) recorded: Vec<Pair>,
    pub(crate) ended: Vec<Pair>,
    pub(crate) layout: Layout,
}

/// `Refusals` tracks fresh-activation refusals by the refusing check's phase, refusals that requested a flip, and
/// the last refusal's check. Beside the last refusal it holds what that refusal hands the caller for a keep: the
/// record the acquisition's bump committed and the layout its first read of the volume record admitted, where
/// the Confirm turned the record it read down as no successor of the bumped one (CONFIRM-JUDGED) or the resume
/// turned its reread of the volume record down for its layout, whether or not the turn-down's marker could be
/// written, and `None` behind every other refusal.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Refusals {
    pub before_commands: u64,
    pub before_fb: u64,
    pub after_fb: u64,
    pub flip_requests: u64,
    pub last: Option<Check>,
    pub(crate) kept: Option<Kept>,
}

impl Refusals {
    fn record(&mut self, refused: &Refused, kept: Option<Kept>) {
        *match refused.check.phase() {
            Phase::BeforeCommands => &mut self.before_commands,
            Phase::BeforeFb => &mut self.before_fb,
            Phase::AfterFb => &mut self.after_fb,
        } += 1;
        self.flip_requests += u64::from(refused.flip.is_some());
        self.last = Some(refused.check.clone());
        // A turn-down whose retention failed is the turn-down that the retention's refusal wraps.
        let turned = match &refused.check {
            Check::Retention { original, .. } => original.as_ref(),
            check => check,
        };
        let turned = matches!(turned, Check::Confirm(StoreError::Successor(_)));
        self.kept = kept.filter(|_| turned);
    }
}

/// Record-authorized fresh activation for one pre-attached volume. The holder identifies the host and
/// attachment; the bounds and reservation limits govern its Report and the page coverage.
#[derive(Debug, Clone, Copy)]
pub struct Fresh {
    pub shard: Shard,
    pub holder: Holder,
    pub bounds: Bounds,
    pub limits: ReservationLimits,
    /// The intervals of one key the coverage keeps on a page.
    pub intervals: usize,
}

impl Fresh {
    pub(crate) fn run<S: Store, L: WatermarkLog>(
        &self,
        client: &mut Client<S, L>,
        plane: &mut impl ControlPlane,
        local: &mut impl LocalRecords,
        device: &mut impl Device,
        refusals: &mut Refusals,
    ) -> Result<Activated, Refused> {
        let mut kept = None;
        let result = self.attempt(client, plane, local, device, &mut kept);
        if let Err(refused) = &result {
            refusals.record(refused, kept);
        }
        result
    }

    /// The acquisition of [`Fresh::run`]. It leaves in `kept` the record the bump committed with the layout of
    /// the enrollment's volume record, once the bump is acknowledged.
    fn attempt<S: Store, L: WatermarkLog>(
        &self,
        client: &mut Client<S, L>,
        plane: &mut impl ControlPlane,
        local: &mut impl LocalRecords,
        device: &mut impl Device,
        kept: &mut Option<Kept>,
    ) -> Result<Activated, Refused> {
        let (shard, volume) = self.records(client, plane)?;
        let read = Target::of(shard.value());
        let held = volume.value();
        let host = self.holder.host;
        if other_instance(&self.holder, held) {
            return Err(Refused {
                check: Check::Local(Local::Binding),
                flip: None,
            });
        }
        let Some(key) = held.enrollment_key(host) else {
            let refusal = if held.live(host).is_some() {
                Enrollment::Key
            } else {
                Enrollment::Unattached
            };
            return Err(Refused {
                check: Check::EnrollRefused(refusal),
                flip: Some(read),
            });
        };
        let record = local
            .persist(&self.holder, read.attempts, key)
            .map_err(|error| Refused {
                flip: (!error.reruns()).then_some(read),
                check: Check::Persist(error),
            })?;
        if !self.holder.binds(record.binding()) {
            return Err(Refused {
                check: Check::Local(Local::Binding),
                flip: Some(read),
            });
        }
        let enrolled = match volume
            .value()
            .enroll(self.holder.host, record.pair(), &self.bounds)
        {
            Ok(Some(next)) => client.replace(&volume, next).map_err(|error| Refused {
                check: Check::EnrollWrite(error),
                flip: None,
            })?,
            Ok(None) => volume,
            Err(refusal) => {
                return Err(Refused {
                    check: Check::EnrollRefused(refusal),
                    flip: Some(read),
                });
            }
        };
        let bumped = self.bump_first(client, plane, local, &shard, &record)?;
        *kept = Some(Kept {
            record: *bumped.committed().value(),
            layout: enrolled.value().layout,
        });
        self.acquire_recorded(client, local, device, bumped, &record, &enrolled)
    }

    fn bump_first<S: Store, L: WatermarkLog>(
        &self,
        client: &mut Client<S, L>,
        plane: &mut impl ControlPlane,
        local: &mut impl LocalRecords,
        shard: &Read<ShardRecord>,
        record: &LocalRecord,
    ) -> Result<Bumped, Refused> {
        let read = Target::of(shard.value());
        let sent = match client.bump(shard) {
            Err(StoreError::Unknown) => self.settle(client, plane, shard, record.pair())?,
            sent => sent,
        };
        sent.map_err(|error| {
            let unknown = matches!(error, StoreError::Unknown);
            let refused = Refused {
                flip: (!uncommitted(&error)).then(|| bump_target(&error, read)),
                check: Check::Bump(error),
            };
            match unknown {
                true => retained(local, record, refused),
                false => refused,
            }
        })
    }

    fn acquire_recorded<S: Store, L: WatermarkLog>(
        &self,
        client: &mut Client<S, L>,
        local: &mut impl LocalRecords,
        device: &mut impl Device,
        bumped: Bumped,
        record: &LocalRecord,
        enrolled: &Read<VolumeRecord>,
    ) -> Result<Activated, Refused> {
        let own = record.pair();
        let committed = bumped.committed().clone();
        let session =
            Session::activate(bumped).expect("the record checks refused an exhausted generation");
        let own_target = session.target();
        let refuse = |check| Refused {
            check,
            flip: Some(own_target),
        };
        device
            .set_host_id(own.exhid)
            .map_err(|failed| refuse(Check::HostId(failed)))?;
        device
            .register(own)
            .map_err(|failed| refuse(Check::Register(failed)))?;
        let fenced = self.boundary(device, own, own_target)?;
        self.look(device, &fenced, (enrolled.value().layout.units, &session))?;
        let tenure = (&session, own_target, &committed);
        let fencing = self.served(client, local, device, &fenced, tenure, record)?;
        Ok(Activated::of(
            session,
            fenced,
            fencing,
            enrolled.value(),
            self.holder.host,
        ))
    }

    fn settle<S: Store, L: WatermarkLog>(
        &self,
        client: &mut Client<S, L>,
        plane: &mut impl ControlPlane,
        first: &Read<ShardRecord>,
        own: Pair,
    ) -> Result<Result<Bumped, StoreError>, Refused> {
        let started = client.pause(0);
        let spent = |now: Option<u64>| {
            let waited = now.zip(started);
            waited.is_some_and(|(now, from)| now.saturating_sub(from) >= SETTLE_SPAN_US)
        };
        for round in 0..SETTLE_ROUNDS {
            if round > 0 && spent(client.pause(SETTLE_WAIT_US)) {
                break;
            }
            let read = self.reads(client);
            if let Ok((shard, _)) = &read
                && first_attempt_over(first.value(), shard.value())
            {
                return Err(Refused {
                    check: Check::Restart,
                    flip: None,
                });
            }
            let judged = read.and_then(|(shard, volume)| {
                self.judged(plane, shard.value(), volume.value())?;
                Ok((shard, volume))
            });
            let (read, volume) = match judged {
                Ok(read) => read,
                Err(_) if client.withdrawn() => break,
                Err(Refused {
                    check: Check::Records(_) | Check::Unobserved,
                    ..
                }) => continue,
                Err(_) => break,
            };
            let stands = read.value().succeeds(first.value()).is_ok()
                && enrolled(&self.holder, volume.value(), own).is_ok();
            if !stands || spent(client.pause(0)) {
                break;
            }
            match client.bump(&read) {
                Ok(bumped) => return Ok(Ok(bumped)),
                Err(error @ (StoreError::Log | StoreError::Regression(_))) => {
                    return Ok(Err(error));
                }
                Err(_) => {}
            }
        }
        Ok(Err(StoreError::Unknown))
    }

    pub(super) fn look(
        &self,
        device: &mut impl Device,
        fenced: &Fenced,
        (units, session): (u64, &Session),
    ) -> Result<(), Refused> {
        let check = match device.look(fenced, units, session) {
            Ok(None) => return Ok(()),
            Ok(Some(held)) => Check::Activation(Fault::Held(held)),
            Err(failed) => Check::Read(failed),
        };
        Err(Refused { check, flip: None })
    }

    fn boundary(
        &self,
        device: &mut impl Device,
        own: Pair,
        own_target: Target,
    ) -> Result<Fenced, Refused> {
        let refuse = |check| Refused {
            check,
            flip: Some(own_target),
        };
        device
            .acquire(own)
            .map_err(|failed| refuse(Check::Acquire(failed)))?;
        let bytes = device
            .report()
            .map_err(|failed| refuse(Check::Report(failed)))?;
        let mut entries = vec![
            Registrant {
                cntlid: 0,
                holder: false,
                pair: own,
            };
            self.limits.registrants() as usize
        ];
        parse(self.limits, &bytes, &mut entries)
            .and_then(|report| Fenced::fresh(&report, own, &self.bounds))
            .map_err(|refusal| refuse(Check::NotSole(refusal)))
    }

    fn served<S: Store, L: WatermarkLog>(
        &self,
        client: &mut Client<S, L>,
        local: &mut impl LocalRecords,
        device: &mut impl Device,
        fenced: &Fenced,
        (session, own_target, committed): (&Session, Target, &Read<ShardRecord>),
        record: &LocalRecord,
    ) -> Result<Fencing, Refused> {
        self.serve_from(client, device, fenced, session, own_target, committed)
            .map_err(|refused| match refused.flip {
                Some(_) => retained(local, record, refused),
                None => refused,
            })
    }

    fn serve_from<S: Store, L: WatermarkLog>(
        &self,
        client: &mut Client<S, L>,
        device: &mut impl Device,
        fenced: &Fenced,
        session: &Session,
        own_target: Target,
        committed: &Read<ShardRecord>,
    ) -> Result<Fencing, Refused> {
        self.activate(device, fenced, session).map_err(|check| {
            let ended = matches!(&check, Check::Read(Failed(Some(status))) | Check::Write(Failed(Some(status)))
                if ends_tenure(*status));
            // ACTIVATION-INERT: a read-back of another tenure's record or of damage proves no volume loss.
            let inert = matches!(check, Check::Activation(_));
            Refused {
                flip: (!ended && !inert).then_some(own_target),
                check,
            }
        })?;
        let confirmed = self.confirm(client, own_target, committed)?;
        // A fence refusal comes from the shard's record or its coverage pages, which a replacement volume reads
        // unchanged, so it requests no flip, as in the restart and takeover sequences.
        let fencing = self
            .fence(client, confirmed.value(), session)
            .map_err(|check| Refused { check, flip: None })?;
        close(client, &confirmed).map_err(|error| Refused {
            check: Check::Confirm(error),
            flip: None,
        })?;
        Ok(fencing)
    }

    fn records<S: Store, L: WatermarkLog>(
        &self,
        client: &mut Client<S, L>,
        plane: &mut impl ControlPlane,
    ) -> Result<(Read<ShardRecord>, Read<VolumeRecord>), Refused> {
        let (shard, volume) = self.reads(client)?;
        self.judged(plane, shard.value(), volume.value())?;
        Ok((shard, volume))
    }

    fn reads<S: Store, L: WatermarkLog>(
        &self,
        client: &mut Client<S, L>,
    ) -> Result<(Read<ShardRecord>, Read<VolumeRecord>), Refused> {
        let unread = |error| Refused {
            check: Check::Records(error),
            flip: None,
        };
        let volume = client
            .read::<VolumeRecord>(Key::Volume(self.holder.volume))
            .map_err(unread)?;
        let shard = client
            .read::<ShardRecord>(Key::Shard(self.shard))
            .map_err(unread)?;
        Ok((shard, volume))
    }

    fn judged(
        &self,
        plane: &mut impl ControlPlane,
        record: &ShardRecord,
        held: &VolumeRecord,
    ) -> Result<(), Refused> {
        let quiet = |check| Refused { check, flip: None };
        if record.reach != Reach::Shared {
            return Err(quiet(Check::Reach(record.reach)));
        }
        if record.active == self.holder.volume
            && record.owner == self.holder.host
            && record.attempts > 0
        {
            return Err(quiet(Check::Restart));
        }
        if record.active != self.holder.volume || record.owner != self.holder.host {
            return Err(quiet(Check::Deposed));
        }
        if let Err(past) = record.within_limit() {
            return Err(quiet(Check::PastLimit(past)));
        }
        let listed = plane.attachments(&self.holder.volume).ok();
        let reads = Reads {
            shard: Some(record),
            volume: Some(held),
            listed: listed.as_deref(),
            peers: &[],
        };
        match poll::fresh(&self.holder, &reads) {
            Verdict::Continue => {}
            Verdict::Unobserved => return Err(quiet(Check::Unobserved)),
            Verdict::Deposed | Verdict::Withdraw => return Err(quiet(Check::Deposed)),
            Verdict::Retire(retirement) => {
                return Err(Refused {
                    flip: Some(retirement.target),
                    check: Check::Volume(retirement.trigger().clone()),
                });
            }
        }
        let refuse = |check| Refused {
            check,
            flip: Some(Target::of(record)),
        };
        if held.source != CreationSource::Provisioned || held.lineage != Lineage::None {
            return Err(refuse(Check::Origin));
        }
        exhausted(record).map_err(|refusal| refuse(Check::Exhausted(refusal)))?;
        // The one refusal of `Fencing::page_bytes` is the page cap, which the fence would find behind the bump.
        if Fencing::page_bytes(record).is_err() {
            return Err(quiet(Check::PageCap));
        }
        Ok(())
    }

    fn activate(
        &self,
        device: &mut impl Device,
        fenced: &Fenced,
        session: &Session,
    ) -> Result<(), Check> {
        let crc = Crc32c::detect();
        let mut step = ActivationStep::new(self.holder.volume, session);
        let mut record = [0; RECORD_LEN];
        let mut action = step.start(crc, &mut record);
        loop {
            action = match action {
                Action::Submit(Command::Write { unit }) => {
                    device.write(fenced, unit, &record).map_err(Check::Write)?;
                    step.written()
                }
                Action::Submit(Command::Read { unit }) => {
                    let bytes = match device.read(fenced, unit) {
                        Err(failed @ Failed(Some(status))) if ends_tenure(status) => {
                            return Err(Check::Read(failed));
                        }
                        result => result.ok(),
                    };
                    step.read(crc, bytes.as_deref())
                }
                Action::Activated => return Ok(()),
                Action::Refused(fault) => return Err(Check::Activation(fault)),
            };
        }
    }

    /// A commit conditioned on `bumped`'s version shows that the record still held the bumped value, so the Confirm
    /// reads the record only after that condition fails or when `bumped` names a checkpoint.
    ///
    /// CONFIRM-JUDGED: the record that read returns is confirmed, and its pages fenced, only as a successor of
    /// `bumped`, the record the acquisition's own bump committed (`restart::succeeds_own`). The comparison stands
    /// behind the checks of the tenure, the active volume and the named checkpoint. A break of the tenure's rule
    /// refuses [`Check::Superseded`] with no flip request. Any other break refuses `Check::Confirm` of
    /// `StoreError::Successor` with the flip of the own tenure, which `served` retains. Neither writes
    /// the record.
    fn confirm<S: Store, L: WatermarkLog>(
        &self,
        client: &mut Client<S, L>,
        own: Target,
        bumped: &Read<ShardRecord>,
    ) -> Result<Read<ShardRecord>, Refused> {
        let refuse = |check| Refused {
            check,
            flip: Some(own),
        };
        let store_refusal = |error| Refused {
            check: Check::Confirm(error),
            flip: confirm_flips(&error).then_some(own),
        };
        let superseded = Refused {
            check: Check::Superseded,
            flip: None,
        };
        if bumped.value().checkpoint.is_none() {
            match client.replace(bumped, *bumped.value()) {
                Err(StoreError::Refused(Refusal::Condition)) => {}
                result => return result.map_err(store_refusal),
            }
        }
        let read = client
            .read::<ShardRecord>(Key::Shard(self.shard))
            .map_err(store_refusal)?;
        let record = *read.value();
        if Target::of(&record) != own || record.active != self.holder.volume {
            return Err(superseded);
        }
        if record.checkpoint.is_some() {
            return Err(refuse(Check::Named));
        }
        match succeeds_own(&record, bumped.value()) {
            Ok(()) => {}
            Err(SuccessorRule::Tenure) => return Err(superseded),
            Err(rule) => return Err(store_refusal(StoreError::Successor(rule))),
        }
        client.replace(&read, record).map_err(store_refusal)
    }

    fn fence<S: Store, L: WatermarkLog>(
        &self,
        client: &mut Client<S, L>,
        record: &ShardRecord,
        session: &Session,
    ) -> Result<Fencing, Check> {
        Fencing::fenced(client, record, session, self.intervals, FENCE_ROUNDS).map_err(|refused| {
            match refused {
                FenceRefused::Fencing(refusal) => Check::Fencing(refusal),
                FenceRefused::Fence(withdraw) => Check::Fence(withdraw),
                FenceRefused::Unresolved { page } => Check::UnresolvedPage { page },
            }
        })
    }
}

/// Before returning a tenure, a start calls `close` to rewrite `written`'s value at `written`'s version.
///
/// Precondition: `written` is the start's own last write of the shard record, and `Fencing::fenced` has fenced
/// every coverage page under the start's session.
pub(super) fn close<S: Store, L: WatermarkLog>(
    client: &mut Client<S, L>,
    written: &Read<ShardRecord>,
) -> Result<Read<ShardRecord>, StoreError> {
    client.replace(written, *written.value())
}

/// Whether `now` holds attempt 1 of the tenure `first` holds, with an empty checkpoint and an empty ancestry.
fn first_attempt_over(first: &ShardRecord, now: &ShardRecord) -> bool {
    let attempt = Target {
        attempts: 1,
        ..Target::of(first)
    };
    now.shard == first.shard
        && now.active == first.active
        && Target::of(now) == attempt
        && now.checkpoint.is_none()
        && now.ancestry.as_slice().is_empty()
}

/// `Refusal::Condition` and `Refusal::Unsent` establish that the write remained uncommitted.
/// When a bump or Confirm returns either refusal, `Refused::flip` is `None`.
fn uncommitted(error: &StoreError) -> bool {
    matches!(
        error,
        StoreError::Refused(Refusal::Condition | Refusal::Unsent)
    )
}

/// Whether a store answer of the Confirm requests the flip of the own tenure. A broken successor rule requests
/// it. The Confirm's writes each write the value they read, so the store client refuses none of them by that
/// rule: the answer is the Confirm's own comparison of the read record with the bumped one (CONFIRM-JUDGED).
fn confirm_flips(error: &StoreError) -> bool {
    matches!(
        error,
        StoreError::Throttled
            | StoreError::Absent
            | StoreError::Codec(_)
            | StoreError::Successor(_)
            | StoreError::Flip(_)
            | StoreError::Stale(_)
            | StoreError::AttemptsExhausted
            | StoreError::Regression(_)
            | StoreError::Withdrawn
            | StoreError::Namespace
    )
}

fn retained(local: &mut impl LocalRecords, record: &LocalRecord, refused: Refused) -> Refused {
    match local.retain_refusal(record) {
        Ok(()) => refused,
        Err(error) => Refused {
            check: Check::Retention {
                original: Box::new(refused.check),
                error,
            },
            flip: refused.flip,
        },
    }
}

fn ends_tenure(status: DeviceStatus) -> bool {
    status.deposes() || ControllerEvent::of_status(status).is_some()
}

#[path = "fresh_resume.rs"]
pub(crate) mod resume;

#[cfg(test)]
#[path = "fresh_tests.rs"]
pub(crate) mod tests;
