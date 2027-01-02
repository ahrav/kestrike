//! Actual volume loss, kept apart from host loss. The reconciler names a replacement volume only on the control
//! plane's evidence that the shard's active volume is lost, and holds for an operator's diagnosis when another volume
//! of the AZ shows impairment or loss at the same time. Host loss, a failed Report and delayed metadata damage are
//! inputs of the takeover and restart paths, and this decision reads only volume health.
//!
//! - LOSS-NEEDS-EVIDENCE: [`decide`] returns [`Decision::Provision`] only for [`Health::Lost`] of the shard
//!   record's active volume while no other volume of the AZ is impaired or lost, on a record of [`Reach::Shared`]
//!   reach; an available or impaired volume, evidence about any other volume, and a record of `Instance` or
//!   `Attached` reach retain it.
//! - CORRELATED-HOLD: a loss beside another impaired or lost volume of the AZ, or at the last generation a session
//!   activates, returns [`Decision::Hold`]. `Reconciler::replacement` latches an unreleased [`Receipt`] of that
//!   replacement held at its [`Phase`], and a create step that reads a held receipt refuses before its provider call,
//!   whatever later evidence for that replacement shows, until
//!   `Reconciler::release_hold`, the operator's write after diagnosis, which clears the hold
//!   and marks it released. The replacement's [`Request`] and its receipt's [`Cause`] identify the hold
//!   ([`HoldId`]): `Reconciler::release_hold` and `Reconciler::latch` return `ReconcileError::Stale` for a receipt
//!   of the same request that states another cause. [`Receipt::succeeds`] admits a same-generation clear of the hold only in
//!   that write, the one that marks the receipt released. A released receipt stays unheld for every later attempt of
//!   its replacement. `Reconciler::create_replacement` and `Reconciler::abandon` open the next attempt held beside
//!   another impaired or lost volume of the AZ unless the receipt is released. A loss observed alone provisions at
//!   once; the count of other impaired volumes is one observation. `Reconciler::create_replacement` latches the hold
//!   itself when it is passed another impaired or lost volume over an unreleased receipt. `Reconciler::add_spare` and
//!   `Reconciler::flip_to` refuse while the receipt holds the volume they name or activate; a hold that latches after
//!   their receipt read does not stop the write that follows it. A decision for a later generation starts that
//!   generation's receipt from its own evidence.
//! - CREATE-AFTER-ISSUE: `Reconciler::create_replacement` reads the receipt, refuses a layout below the floor and an
//!   open receipt whose generation the shard record already holds, and commits [`Phase::Issued`] by an exact-version write
//!   before it calls the [`Provider`], so a hold that latched first fails that write's condition and no create
//!   reaches the provider from a read of a held receipt. A hold latched after the issue write moves the receipt off
//!   the read that step writes over, so the step's attempt raise or volume write fails its condition, and after the
//!   release the attempt repeats its token. Within one attempt the phase advances from `Open` to `Issued` to
//!   `Created` and keeps its place across a hold and its release, so an attempt whose create may have reached the
//!   provider stays `Issued` until the receipt records its volume.
//! - IDEMPOTENT-PROVISIONING: the shard's durable [`Receipt`] names the namespace, shard and generation of the
//!   replacement, the layout every attempt creates, and the attempt whose [`Receipt::token`] the create request
//!   carries, all written before the create, and the volume the create returned, written after its provisioned volume
//!   record. A reconciler that restarts reads the receipt: an issued attempt repeats the create under the same token
//!   and layout, which a [`Provider`] answers with the volume that token created, and a receipt that records the volume
//!   sends the provider no create and no settling read and returns its volume record. A volume record
//!   of another value under the returned name refuses
//!   with the receipt still issued, so a retry meets the same conflicting record. Three events raise the attempt
//!   and so the token: a create refused for good, [`CreateError::Failed`], which made zero volumes; a settling read
//!   that shows zero volumes under the issued token; and `Reconciler::abandon` after the
//!   recorded volume is retired on the caller's evidence of its failure. The provider judges each token alone, so a
//!   reconciler whose receipt read predates another's attempt raise still sends the earlier attempt's token; that
//!   create makes no volume while the provider retains that token's outcome ([`Provider`]). A provider that forgets a
//!   token answers a repeat of it with a new volume, so a first volume whose response was lost before the receipt
//!   recorded it is orphaned, and a stale attempt's repeat makes a volume no receipt records. A token never meets other
//!   parameters, since the receipt fixes the layout. The caller then runs `record_attach`, `add_spare` and `flip`
//!   to `g + 1`, and its owner activates by the fresh path at `E = 0`, a cold start distinct from the takeover of a
//!   retained volume. An issued attempt repeats its token when another volume's flip moved the shard record to its
//!   generation; the step records the returned volume and returns `Stale`. `Reconciler::replacement` starts a later
//!   generation's receipt only over a receipt that is not issued, so the receipt keeps the token until the volume it
//!   made is recorded.
//!   A create over a receipt that records its volume returns `Stale` once the shard record holds its generation.
//!   When the receipt records the volume, `Reconciler::create_replacement` returns `ReconcileError::Unlisted` if `Provider::read_volume` fails or `ReconcileError::Layout` if `Layout::check_listed` rejects the record's layout.
//! - JUDGED-TENURE: a receipt can store a [`JudgedTenure`], the owner, attempt `E` and label state of the tenure whose
//!   device was judged lost. Within one generation a prior `judged` requires a `judged` with the same `owner` and an
//!   equal or higher `attempts`, across each raise of the create attempt.
//! - SETTLE-AFTER-REFUSAL: a receipt records a token's volume at most once, and every create the provider
//!   receives carries a layout [`Provider::admits`] admits. An open receipt of a refused layout stays open
//!   at its issue. For an issued receipt of a refused layout the create step calls
//!   [`Provider::settle`], the provider's read of the volumes that carry the receipt's token. The step records
//!   the one volume that read verifies through the writes a create's volume takes: the conditional create of
//!   its provisioned record, then the exact-version receipt write of [`Phase::Created`], which
//!   [`Receipt::succeeds`] admits once for an attempt. A complete read that shows zero volumes under the token
//!   raises the attempt. The zone loop passes that answer on only after a second empty read of the attempt,
//!   `create_settle_us` or more after the first. Two empty listings bound the delay of a listing; a create that
//!   lands later still makes a volume. A volume that carries the earlier token afterwards stays outside every
//!   receipt, as a stale attempt's volume does. A failed read, several volumes under the token, and one volume that differs
//!   from the volume the token's create makes each return [`SettleError`] and leave the receipt issued.
//! - UNFENCED-EXIT: [`unfenced`] returns [`Decision::Provision`] for a record of `Shared` reach with no standby,
//!   checkpoint, cut or ancestry only when its owner reads [`HostEvidence::Lost`], and [`Decision::Hold`] for the
//!   same record when the caller passes a hold. [`unfenced`] starts receipts with cause [`Cause::OwnerLostUnfenced`] in
//!   receipt format [`RECEIPT_CAUSE_VERSION`],
//!   which [`causes_written`] admits to a write; [`decide`] reads volume health alone. [`Receipt::succeeds`]
//!   admits one change of cause, from [`Cause::OwnerLostUnfenced`] to [`Cause::Loss`], to an `Open`, unheld and
//!   unreleased receipt of the same request: at the same attempt over an `Open` receipt and at the next attempt
//!   over a `Created` receipt.

use std::marker::PhantomData;

use crate::failover::attachments::{InstanceId, Unlisted};
use crate::failover::flip::next_generation;
use crate::failover::records::{
    ATTEMPTS_MAX, CodecError, Host, Label, LabelState, Layout, LayoutRefusal, Namespace, Reach,
    Reader, Record, ShardRecord, SuccessorRule, VOLUME, VolumeId, head,
};
use crate::failover::report::{
    Ended, Metadata, Phase as OwnerPhase, RecordedRole, VolumeEntry, held_tenure,
};
use crate::failover::retire::Target;
use crate::failover::zone_loop::evidence::{HostEvidence, loss_run};
use crate::failover::zone_loop::observe::ShardRecords;
use crate::net::ownership::{Shard, ShardGeneration};

/// The control plane's evidence about one volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Health {
    Available,
    Impaired,
    /// The control plane reports the volume's data lost.
    Lost,
}

/// The replacement volume of one shard generation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Request {
    pub namespace: Namespace,
    pub shard: Shard,
    /// The generation the replacement becomes active at, one above the lost volume's.
    pub generation: ShardGeneration,
}

/// `HoldId` identifies a correlated hold by its replacement's [`Request`], its receipt's [`Cause`] and, where
/// `attempt` is `Some`, the receipt's attempt (CORRELATED-HOLD). `From<Request>` gives the hold of a volume loss,
/// [`Cause::Loss`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HoldId {
    pub request: Request,
    pub cause: Cause,
    pub attempt: Option<u32>,
}

impl From<Request> for HoldId {
    fn from(request: Request) -> Self {
        Self {
            request,
            cause: Cause::Loss,
            attempt: None,
        }
    }
}

impl From<&Receipt> for HoldId {
    fn from(receipt: &Receipt) -> Self {
        Self {
            request: receipt.request,
            cause: receipt.cause,
            attempt: Some(receipt.attempt),
        }
    }
}

/// What the reconciler does about the shard's active volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// Keep the volume active; the takeover and restart paths recover its hosts.
    Retain,
    Provision(Request),
    /// Provision nothing until an operator diagnoses the AZ: the replacement to latch the hold for, `None` at the
    /// last generation a replacement can activate, which admits no replacement.
    Hold(Option<Request>),
}

/// The decision for `record`'s active volume given `evidence`, the health the control plane reports for one volume,
/// while `others` other volumes of the AZ are impaired or lost. A replacement names a generation of at most
/// `2^32 - 2`, the last one a session activates. A record of `Instance` or `Attached` reach retains for every
/// evidence.
pub fn decide(record: &ShardRecord, evidence: (VolumeId, Health), others: usize) -> Decision {
    if record.reach != Reach::Shared || evidence != (record.active, Health::Lost) {
        return Decision::Retain;
    }
    replaced(record, others)
}

fn replaced(record: &ShardRecord, others: usize) -> Decision {
    match next(record) {
        Some(request) if others == 0 => Decision::Provision(request),
        request => Decision::Hold(request),
    }
}

/// Why a replacement receipt was started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause {
    /// The control plane reports the active volume's data lost ([`decide`]).
    Loss,
    /// The loop judged `owner` lost at attempt `attempts` of a generation that no session fenced ([`unfenced`]).
    /// `run` counts the consecutive generations, this receipt's included, that such a receipt replaced.
    OwnerLostUnfenced {
        owner: Host,
        attempts: u32,
        run: u32,
    },
}

impl Cause {
    /// The run of an [`Cause::OwnerLostUnfenced`] receipt, and zero for [`Cause::Loss`].
    pub fn run(self) -> u32 {
        match self {
            Self::Loss => 0,
            Self::OwnerLostUnfenced { run, .. } => run,
        }
    }

    pub(crate) fn names(self, record: &ShardRecord) -> bool {
        let Self::OwnerLostUnfenced {
            owner, attempts, ..
        } = self
        else {
            return false;
        };
        owner == record.owner && attempts <= record.attempts
    }
}

pub(crate) fn unserved(record: &ShardRecord) -> bool {
    record.reach == Reach::Shared
        && record.checkpoint.is_none()
        && record.cut == 0
        && record.ancestry.as_slice().is_empty()
}

/// The decision for `record` given the loop's evidence `owner` about the host the record names owner
/// (UNFENCED-EXIT). `hold` is the caller's reading that another volume of the AZ is impaired or lost, that
/// another owner reads lost on the same tick, or that the replaced generation was itself made by such a receipt.
/// The caller reads coverage page 0 and the completed replacement; this decision reads the record and the
/// evidence alone.
pub fn unfenced(record: &ShardRecord, owner: HostEvidence, hold: bool) -> Decision {
    if !unserved(record) || record.standby.is_some() || owner != HostEvidence::Lost {
        return Decision::Retain;
    }
    match next(record) {
        Some(request) if !hold => Decision::Provision(request),
        request => Decision::Hold(request),
    }
}

/// `next` returns the request for generation `g + 1` of `record` when `g + 1 <= 2^32 - 2`, the last generation a
/// session activates, and `None` otherwise.
fn next(record: &ShardRecord) -> Option<Request> {
    next_generation(record).map(|generation| Request {
        namespace: record.namespace,
        shard: record.shard,
        generation,
    })
}

/// Evidence that the tenure [`Evidence::mark`] names lost its device. [`Evidence::opened`] and
/// [`Evidence::instance`] build it from one shard's [`Rows`].
///
/// Only code within the crate can call [`Evidence::opened`] and [`Evidence::instance`]. `Evidence` is move-only and
/// bound to its originating thread.
///
/// ```compile_fail,E0277
/// # use kestrike::failover::loss::Evidence;
/// fn sent<T: Send>() {}
/// sent::<Evidence>();
/// ```
///
/// ```compile_fail,E0277
/// # use kestrike::failover::loss::Evidence;
/// fn cloned<T: Clone>() {}
/// cloned::<Evidence>();
/// ```
///
/// ```compile_fail,E0624
/// # use kestrike::failover::loss::Evidence;
/// let opened = Evidence::opened;
/// ```
///
/// ```compile_fail,E0624
/// # use kestrike::failover::loss::Evidence;
/// let ended = Evidence::instance;
/// ```
#[derive(Debug)]
pub struct Evidence {
    shard: Shard,
    generation: ShardGeneration,
    volume: VolumeId,
    mark: JudgedTenure,
    others: usize,
    unsent: PhantomData<*const ()>,
}

pub(crate) struct Rows<'a> {
    pub(crate) records: &'a ShardRecords,
    pub(crate) owner: Option<HostEvidence>,
    pub(crate) parked_us: u64,
    pub(crate) dwell_us: u64,
    pub(crate) terminated: &'a [InstanceId],
    pub(crate) error_views: Option<u32>,
    pub(crate) loss_ticks: u32,
}

impl Rows<'_> {
    fn failed(&self) -> bool {
        let (judged, run) = (&self.records.judgement, loss_run(self.loss_ticks));
        self.records.record.reach == Reach::Attached
            && judged.complete
            && judged.streak >= run
            && self.error_views.is_some_and(|views| views >= run)
    }

    fn evidence(&self) -> Evidence {
        let record = &self.records.record;
        Evidence {
            shard: record.shard,
            generation: record.generation,
            volume: record.active,
            mark: JudgedTenure::of(record),
            others: match self.failed() {
                true => self.records.judgement.others,
                false => 0,
            },
            unsent: PhantomData,
        }
    }
}

pub(crate) fn refused(records: &ShardRecords) -> bool {
    let record = &records.record;
    let Some(tenure) = held_tenure(Target::of(record)) else {
        return false;
    };
    let committed = JudgedTenure::of(record).committed;
    let entries: &[(Host, VolumeEntry)] = &records.entries;
    entries.iter().any(|(host, entry)| {
        *host == record.owner
            && (entry.shard, entry.volume) == (record.shard, record.active)
            && entry.role == Some(RecordedRole::Owner)
            && entry.tenure == Some(tenure)
            && (entry.phase, entry.ended) == (Some(OwnerPhase::Parked), Some(Ended::Refused))
            && entry.serving.is_none()
            && entry.readiness.is_none()
            && match entry.metadata {
                Some(Metadata::OtherDevice) => true,
                Some(Metadata::BlankDevice) => committed,
                _ => false,
            }
    })
}

pub(crate) fn tick_judges(
    records: &ShardRecords,
    owner: Option<HostEvidence>,
    (instances, volumes): (bool, bool),
) -> bool {
    let tenure = match refused(records) {
        true => matches!(owner, Some(HostEvidence::Live | HostEvidence::Lost)),
        false => instances,
    };
    tenure && (records.record.reach != Reach::Attached || volumes)
}

impl Evidence {
    pub(crate) fn opened(rows: &Rows<'_>) -> Option<Self> {
        let record = &rows.records.record;
        let committed = JudgedTenure::of(record).committed;
        let parked = refused(rows.records);
        let settled = !committed || rows.parked_us >= rows.dwell_us;
        let live = rows.owner == Some(HostEvidence::Live);
        let admitted = match record.reach {
            Reach::Shared => false,
            Reach::Instance => true,
            Reach::Attached => rows.error_views == Some(0) || rows.failed(),
        };
        (admitted && parked && live && settled).then(|| rows.evidence())
    }

    pub(crate) fn instance(rows: &Rows<'_>) -> Option<Self> {
        let record = &rows.records.record;
        let volume = &rows.records.active;
        let named = match record.binding {
            Some(binding) => binding.instance,
            None if record.attempts == 0 && volume.attached_once(record.owner) => {
                volume.events.first()?.instance?
            }
            None => return None,
        };
        let admitted = match record.reach {
            Reach::Shared => false,
            Reach::Instance => true,
            Reach::Attached => rows.failed(),
        };
        let ended = rows.terminated.contains(&named);
        #[cfg(test)]
        let ended = ended
            || (tests::planted(tests::Plant::TakesAnyEndedInstance) && !rows.terminated.is_empty());
        (admitted && ended).then(|| rows.evidence())
    }

    pub fn mark(&self) -> JudgedTenure {
        self.mark
    }
}

pub fn single_reach(record: &ShardRecord, evidence: &Evidence) -> Decision {
    let judged = (evidence.shard, evidence.generation, evidence.volume);
    let lost = record.reach != Reach::Shared
        && (record.shard, record.generation, record.active) == judged
        && JudgedTenure::of(record) == evidence.mark;
    match lost {
        true => replaced(record, evidence.others),
        false => Decision::Retain,
    }
}

/// Why a provider's create returned no volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreateError {
    /// The outcome is unknown; a repeat under the same token returns the volume it created, if any.
    Unknown,
    /// The create was refused for good and made no volume.
    Failed,
}

/// Why a provider's read of a token's volumes left the token unsettled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettleError {
    /// The read failed or its answer was incomplete, so the token's volumes stay unknown.
    Unread,
    /// A complete read showed several volumes that carry the token, or one that differs from the volume a create
    /// under the token for the receipt's layout makes.
    Ambiguous,
    /// A complete read listed zero volumes under the token, and the caller holds no earlier such read of the
    /// same attempt. The zone loop returns it for the first empty read and raises the attempt on a second one a
    /// settle time later.
    Unconfirmed,
}

/// The volume provider. A create under a token whose outcome it retains returns that token's volume, a volume that
/// failed after its create included, or `Failed` when that attempt was refused and made no volume
/// (IDEMPOTENT-PROVISIONING).
pub trait Provider {
    /// Creates a volume of `layout` for the create request `token`.
    ///
    /// # Errors
    ///
    /// [`CreateError`].
    fn create(&mut self, token: &str, layout: Layout) -> Result<VolumeId, CreateError>;

    /// The provider checks `layout` against its configuration.
    ///
    /// # Errors
    ///
    /// The provider returns [`LayoutRefusal`] when it refuses `layout` under every token.
    fn admits(&self, _layout: &Layout) -> Result<(), LayoutRefusal> {
        Ok(())
    }

    /// Reads the volume that a create under `token` for `layout` made, through read requests alone
    /// (SETTLE-AFTER-REFUSAL). `Ok(Some(volume))` is the one volume that carries `token`, verified as the volume
    /// such a create makes. `Ok(None)` is a complete read in which zero volumes carry `token`. The create step
    /// calls `settle` only for an issued token whose layout [`Provider::admits`] refuses.
    ///
    /// # Errors
    ///
    /// [`SettleError`]. The default body returns [`SettleError::Unread`].
    fn settle(&mut self, _token: &str, _layout: Layout) -> Result<Option<VolumeId>, SettleError> {
        Err(SettleError::Unread)
    }

    /// Reads the volume's capacity and tagged layout.
    ///
    /// # Errors
    ///
    /// Returns [`Unlisted`] if the provider cannot obtain a complete listing for the volume.
    fn read_volume(&mut self, _volume: VolumeId) -> Result<ListedLayout, Unlisted> {
        Err(Unlisted)
    }
}
pub(crate) fn settles_by_read(provider: &impl Provider, layout: &Layout) -> bool {
    layout.check_created().is_err() || provider.admits(layout).is_err()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListedLayout {
    /// Volume capacity in storage units.
    pub units: u64,
    /// Layout from the volume's layout tag.
    pub layout: Option<Layout>,
}

pub(crate) const RECEIPT_VERSION: u16 = 1;
/// The format of a receipt that carries a [`FenceMark`].
pub(crate) const RECEIPT_FENCE_VERSION: u16 = 2;
/// The format of a receipt that carries [`Cause::OwnerLostUnfenced`].
pub(crate) const RECEIPT_CAUSE_VERSION: u16 = 4;
/// Outside tests, a write may introduce a [`FenceMark`] only where `RECEIPT_WRITE_MAX >= RECEIPT_FENCE_VERSION`
/// ([`marks_written`]). A build without the lab cfg holds the ceiling at format 1: it reads a marked receipt, keeps
/// a stored mark through each rewrite inside its attempt and introduces none.
#[cfg(not(kestrike_lab))]
pub(crate) const RECEIPT_WRITE_MAX: u16 = RECEIPT_VERSION;
/// The ceiling of a lab build, the one build outside tests whose writes may introduce a [`FenceMark`]. The
/// receipt's row of `FormatSet::current` ends that build's write range at format 2, so the deploy gate admits it
/// beside a build that reads format 2 and refuses it beside one that reads format 1 alone. The zone loop of such a
/// build writes the mark only in a zone that holds no disk which one host reaches (MARK-WRITER,
/// `ZoneView::marks_written`).
#[cfg(kestrike_lab)]
pub(crate) const RECEIPT_WRITE_MAX: u16 = RECEIPT_FENCE_VERSION;
/// The format of a receipt that carries a [`JudgedTenure`].
pub(crate) const RECEIPT_JUDGED_VERSION: u16 = 3;
/// Outside tests, a write may introduce a [`JudgedTenure`] only where
/// `RECEIPT_JUDGED_WRITE_MAX >= RECEIPT_JUDGED_VERSION` ([`judged_written`]).
pub(crate) const RECEIPT_JUDGED_WRITE_MAX: u16 = RECEIPT_VERSION;
pub(crate) const RECEIPT_CAUSE_WRITE_MAX: u16 = RECEIPT_VERSION;

pub(crate) const fn write_max([marks, judged, cause]: [u16; 3]) -> u16 {
    let high = if marks > judged { marks } else { judged };
    if cause > high { cause } else { high }
}

const _: () = assert!(
    matches!(RECEIPT_WRITE_MAX, RECEIPT_VERSION | RECEIPT_FENCE_VERSION)
        && matches!(
            RECEIPT_JUDGED_WRITE_MAX,
            RECEIPT_VERSION | RECEIPT_JUDGED_VERSION
        )
        && matches!(
            RECEIPT_CAUSE_WRITE_MAX,
            RECEIPT_VERSION | RECEIPT_CAUSE_VERSION
        ),
    "a receipt ceiling is format 1 or its own mark's format"
);

#[cfg(test)]
thread_local! {
    static MARK_WRITER: core::cell::Cell<bool> = const { core::cell::Cell::new(true) };
    static JUDGED_WRITER: core::cell::Cell<bool> = const { core::cell::Cell::new(true) };
    static CAUSE_CLOSED: core::cell::Cell<bool> = const { core::cell::Cell::new(true) };
}

#[cfg(test)]
pub(crate) struct WriterHeld(&'static std::thread::LocalKey<core::cell::Cell<bool>>);

#[cfg(test)]
impl WriterHeld {
    pub(crate) fn set() -> Self {
        Self::hold(&MARK_WRITER)
    }

    pub(crate) fn judged() -> Self {
        Self::hold(&JUDGED_WRITER)
    }

    pub(crate) fn caused() -> Self {
        Self::hold(&CAUSE_CLOSED)
    }

    fn hold(writer: &'static std::thread::LocalKey<core::cell::Cell<bool>>) -> Self {
        assert!(writer.replace(false), "one guard holds a mark's writer");
        Self(writer)
    }
}

#[cfg(test)]
impl Drop for WriterHeld {
    fn drop(&mut self) {
        self.0.set(true);
    }
}

/// Whether this build's writes may introduce a [`FenceMark`].
pub(crate) fn marks_written() -> bool {
    #[cfg(test)]
    if MARK_WRITER.with(core::cell::Cell::get) {
        return true;
    }
    RECEIPT_WRITE_MAX >= RECEIPT_FENCE_VERSION
}

/// Whether this build writes a receipt that introduces [`Cause::OwnerLostUnfenced`].
///
/// While it answers false no unfenced exit starts and no seal of one is written (`Reconciler::seal`). The bar of
/// coverage page 0 (`Reconciler::page_zero`) can still run, for a receipt of that cause that a store already
/// holds. The seal and the bar write page 0 only where it reads unfenced, in the format it was read in, and the
/// store client refuses a write of a page in format 1 with `CodecError::Version` (PAGE-WRITES in
/// `storage::store::client`). So over a page 0 of format 1 that reads unfenced neither writes the page. The bar
/// ends in that refusal of the client's. The seal ends there only where this function answers true: while it
/// answers false the reconciler refuses the seal first, at this ceiling, with `SuccessorRule::State`. A page 0
/// that reads sealed or fenced, or that cannot be judged, is taken as it reads, in either format, with no write.
/// So a shard of shared reach whose page 0 stands unfenced in format 1 cannot leave the exit while its owner stays
/// lost and its volume stays available: a tenure's fence write alone stores a page in format 2. For such a shard
/// the exit opens only in a build whose reconciler writes page 0 over a page of format 1.
pub(crate) fn causes_written() -> bool {
    #[cfg(test)]
    if !CAUSE_CLOSED.with(core::cell::Cell::get) {
        return true;
    }
    RECEIPT_CAUSE_WRITE_MAX >= RECEIPT_CAUSE_VERSION
}

/// Whether this build's writes may introduce a [`JudgedTenure`].
pub(crate) fn judged_written() -> bool {
    #[cfg(test)]
    if JUDGED_WRITER.with(core::cell::Cell::get) {
        return true;
    }
    RECEIPT_JUDGED_WRITE_MAX >= RECEIPT_JUDGED_VERSION
}

/// A receipt's encoded length.
pub const RECEIPT_LEN: usize = 4 + 2 + 16 + 4 + 4 + 4 + 20 + 1 + 1 + 1 + VOLUME;
/// The encoded length of a receipt that carries a [`FenceMark`]: [`RECEIPT_LEN`], then the mark's volume field, its
/// run and its origin.
pub const RECEIPT_FENCE_LEN: usize = RECEIPT_LEN + VOLUME + 4 + 8;
/// The encoded length of a receipt that carries [`Cause::OwnerLostUnfenced`]: [`RECEIPT_FENCE_LEN`], then the
/// cause's owner, attempts and run.
pub const RECEIPT_CAUSE_LEN: usize = RECEIPT_FENCE_LEN + 8 + 4 + 4;
/// The encoded length of a receipt that carries a [`JudgedTenure`]: [`RECEIPT_LEN`], then the tenure's owner, its
/// attempt and its label byte.
pub const RECEIPT_JUDGED_LEN: usize = RECEIPT_LEN + 8 + 4 + 1;

/// Where one attempt of a replacement stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// The attempt awaits its create's issue.
    Open,
    /// The create was issued under the attempt's token and its volume is not recorded.
    Issued,
    /// The attempt's create returned this volume.
    Created(VolumeId),
}

impl Phase {
    /// The volume the attempt's create returned, recorded in the receipt.
    pub fn volume(self) -> Option<VolumeId> {
        match self {
            Self::Created(volume) => Some(volume),
            Self::Open | Self::Issued => None,
        }
    }

    fn rank(self) -> u8 {
        match self {
            Self::Open => 0,
            Self::Issued => 1,
            Self::Created(_) => 2,
        }
    }
}

/// One shard's replacement receipt: the replacement it is for, the layout every attempt creates, the attempt, its
/// [`Phase`], whether the operator released a hold of this replacement, and at most one of two marks: the loss fence's
/// mark of the attempt, or the tenure whose device was judged lost.
/// The encoding starts with the magic `RPLC`. The encoding contains the format version, namespace, shard,
/// generation, attempt, layout `(M, K, S, N_max)`, phase byte, held and released flags, and volume field. The volume
/// field stores [`Phase::volume`] when present and zero otherwise. A receipt with a fence mark encodes format 2: format
/// 1's fields, then the mark's volume field, its run and its origin. A receipt with a judged tenure encodes format 3:
/// format 1's fields, then the tenure's owner, its attempt and one byte, 1 for a committed label and 0 otherwise.
/// If both marks are present, `encode` writes them consecutively and `decode` refuses the resulting length.
/// Multi-byte fields use big-endian encoding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Receipt {
    pub request: Request,
    pub layout: Layout,
    /// The create attempt, from 1.
    pub attempt: u32,
    pub phase: Phase,
    /// An operator hold keeps the replacement at its phase until release.
    pub held: bool,
    pub released: bool,
    /// The loss fence's mark of this attempt (FENCE-MARK).
    pub fence: Option<FenceMark>,
    /// The tenure whose device was judged lost (JUDGED-TENURE).
    pub judged: Option<JudgedTenure>,
    pub cause: Cause,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FenceMark {
    /// The active volume the fence displaces.
    pub volume: VolumeId,
    /// The run of complete views of the loss judgement that admitted the fence.
    pub streak: u32,
    /// The fence's settle origin in microseconds on the writer's survey clock.
    pub origin_us: u64,
}

/// The tenure of the lost volume, whose generation is one below [`Request::generation`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JudgedTenure {
    pub owner: Host,
    /// The owner's attempt `E`, at most [`ATTEMPTS_MAX`]; 0 for an owner that ended ahead of its first bump.
    pub attempts: u32,
    /// Whether the shard record's label read committed. A pending label and no label both read `false`.
    pub committed: bool,
}

impl JudgedTenure {
    pub(crate) fn of(record: &ShardRecord) -> Self {
        let committed = |label: Label| label.state == LabelState::Committed;
        Self {
            owner: record.owner,
            attempts: record.attempts,
            committed: record.label.is_some_and(committed),
        }
    }
}

/// A token's length: the namespace's 32 hex digits, then three fields of a hyphen and 8 hex digits.
const TOKEN_LEN: usize = 32 + 3 * 9;

impl Receipt {
    /// The create request's idempotency token: the namespace, shard, generation and attempt in hex, 59 ASCII bytes.
    pub fn token(&self) -> String {
        let request = &self.request;
        let mut token = Vec::with_capacity(TOKEN_LEN);
        hex(&mut token, &request.namespace.bytes());
        let generation = request.generation.get() as u32;
        for field in [request.shard.get(), generation, self.attempt] {
            token.push(b'-');
            hex(&mut token, &field.to_be_bytes());
        }
        String::from_utf8(token).expect("hex digits and hyphens are ASCII")
    }

    /// Whether the receipt's fence mark, if any, stands on a [`Phase::Created`] attempt and names a volume other than
    /// the one the attempt created.
    fn marks_created(&self) -> bool {
        self.fence
            .is_none_or(|mark| (self.phase.volume()).is_some_and(|created| created != mark.volume))
    }

    /// `follows` returns true for a [`Cause::Loss`] receipt. For [`Cause::OwnerLostUnfenced`] it requires
    /// `prior`'s generation to be one below this receipt's, `prior` to record a created volume, and `run` to be
    /// one above `prior.cause.run()`.
    fn follows(&self, prior: &Self) -> bool {
        let Cause::OwnerLostUnfenced { run, .. } = self.cause else {
            return true;
        };
        let replaced = prior.request.generation.get().checked_add(1);
        replaced == Some(self.request.generation.get())
            && prior.phase.volume().is_some()
            && prior.cause.run().checked_add(1) == Some(run)
            && !self.released
            && (self.held || run == 1)
    }
}

fn hex(out: &mut Vec<u8>, bytes: &[u8]) {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    for &byte in bytes {
        out.extend([
            DIGITS[usize::from(byte >> 4)],
            DIGITS[usize::from(byte & 0xf)],
        ]);
    }
}

impl Record for Receipt {
    fn encode(&self) -> Vec<u8> {
        let mut out = head(b"RPLC", RECEIPT_VERSION, RECEIPT_LEN);
        out.extend(self.request.namespace.bytes());
        out.extend(self.request.shard.get().to_be_bytes());
        out.extend((self.request.generation.get() as u32).to_be_bytes());
        out.extend(self.attempt.to_be_bytes());
        out.extend(self.layout.units.to_be_bytes());
        out.extend(self.layout.slots.to_be_bytes());
        out.extend(self.layout.slot_units.to_be_bytes());
        out.extend(self.layout.entries.to_be_bytes());
        let phase = match self.phase {
            Phase::Open => 0,
            Phase::Issued => 1,
            Phase::Created(_) => 2,
        };
        out.push(phase);
        out.push(u8::from(self.held));
        out.push(u8::from(self.released));
        out.extend(self.phase.volume().map_or([0; VOLUME], |v| v.field()));
        let exit = match self.cause {
            Cause::Loss => None,
            Cause::OwnerLostUnfenced {
                owner,
                attempts,
                run,
            } => Some((owner, attempts, run)),
        };
        if let Some((owner, attempts, run)) = exit {
            out[4..6].copy_from_slice(&RECEIPT_CAUSE_VERSION.to_be_bytes());
            out.reserve_exact(RECEIPT_CAUSE_LEN - RECEIPT_LEN);
            out.extend(self.fence.map_or([0; VOLUME], |mark| mark.volume.field()));
            out.extend(self.fence.map_or(0, |mark| mark.streak).to_be_bytes());
            out.extend(self.fence.map_or(0, |mark| mark.origin_us).to_be_bytes());
            out.extend(owner.get().to_be_bytes());
            out.extend(attempts.to_be_bytes());
            out.extend(run.to_be_bytes());
        } else if let Some(mark) = self.fence {
            out[4..6].copy_from_slice(&RECEIPT_FENCE_VERSION.to_be_bytes());
            out.reserve_exact(RECEIPT_FENCE_LEN - RECEIPT_LEN);
            out.extend(mark.volume.field());
            out.extend(mark.streak.to_be_bytes());
            out.extend(mark.origin_us.to_be_bytes());
        }
        if let Some(judged) = self.judged {
            out[4..6].copy_from_slice(&RECEIPT_JUDGED_VERSION.to_be_bytes());
            out.reserve_exact(RECEIPT_JUDGED_LEN - RECEIPT_LEN);
            out.extend(judged.owner.get().to_be_bytes());
            out.extend(judged.attempts.to_be_bytes());
            out.push(u8::from(judged.committed));
        }
        out
    }

    fn decode(bytes: &[u8]) -> Result<Self, CodecError> {
        let version = match bytes.len() {
            RECEIPT_LEN => RECEIPT_VERSION,
            RECEIPT_FENCE_LEN => RECEIPT_FENCE_VERSION,
            RECEIPT_CAUSE_LEN => RECEIPT_CAUSE_VERSION,
            RECEIPT_JUDGED_LEN => RECEIPT_JUDGED_VERSION,
            _ => return Err(CodecError::Length),
        };
        let mut r = Reader::open(bytes, b"RPLC", version)?;
        let request = Request {
            namespace: Namespace::new(r.take()?).ok_or(CodecError::Field)?,
            shard: Shard::new(r.u32()?).ok_or(CodecError::Field)?,
            generation: ShardGeneration::new(r.u32()?.into())
                .filter(|g| g.get() < u64::from(u32::MAX))
                .ok_or(CodecError::Field)?,
        };
        let attempt = r.u32()?;
        if attempt == 0 {
            return Err(CodecError::Field);
        }
        let layout = Layout {
            units: r.u64()?,
            slots: r.u32()?,
            slot_units: r.u32()?,
            entries: r.u32()?,
        };
        let (tag, held) = (r.pick(&[0u8, 1, 2])?, r.pick(&[false, true])?);
        let released = r.pick(&[false, true])?;
        if held && released {
            return Err(CodecError::Flag);
        }
        let field = r.take::<VOLUME>()?;
        let volume = (field != [0; VOLUME])
            .then(|| VolumeId::from_field(&field).ok_or(CodecError::Field))
            .transpose()?;
        let phase = match (tag, volume) {
            (0, None) => Phase::Open,
            (1, None) => Phase::Issued,
            (2, Some(volume)) => Phase::Created(volume),
            (2, None) => return Err(CodecError::Field),
            _ => return Err(CodecError::Flag),
        };
        let fence = match version {
            RECEIPT_VERSION | RECEIPT_JUDGED_VERSION => None,
            _ => {
                let field = r.take::<VOLUME>()?;
                let (streak, origin_us) = (r.u32()?, r.u64()?);
                let unmarked = field == [0; VOLUME] && (streak, origin_us) == (0, 0);
                if unmarked && version == RECEIPT_CAUSE_VERSION {
                    None
                } else {
                    let volume = VolumeId::from_field(&field).ok_or(CodecError::Field)?;
                    if phase.volume().is_none_or(|created| created == volume) {
                        return Err(CodecError::Field);
                    }
                    Some(FenceMark {
                        volume,
                        streak,
                        origin_us,
                    })
                }
            }
        };
        let cause = match version {
            RECEIPT_CAUSE_VERSION => {
                let (owner, attempts, run) = (r.host()?, r.u32()?, r.u32()?);
                let replaced = request.generation.get().saturating_sub(2);
                if attempts > ATTEMPTS_MAX || run == 0 || u64::from(run) > replaced {
                    return Err(CodecError::Field);
                }
                if run > 1 && !(held || released) {
                    return Err(CodecError::Flag);
                }
                Cause::OwnerLostUnfenced {
                    owner,
                    attempts,
                    run,
                }
            }
            _ => Cause::Loss,
        };
        let judged = match version {
            RECEIPT_JUDGED_VERSION => {
                let (owner, attempts) = (r.host()?, r.u32()?);
                if attempts > ATTEMPTS_MAX {
                    return Err(CodecError::Field);
                }
                Some(JudgedTenure {
                    owner,
                    attempts,
                    committed: r.pick(&[false, true])?,
                })
            }
            _ => None,
        };
        Ok(Self {
            request,
            layout,
            attempt,
            phase,
            held,
            released,
            fence,
            cause,
            judged,
        })
    }

    /// A successor preserves its namespace and shard and has a nondecreasing generation. When namespace and shard match,
    /// `succeeds` returns `Err(SuccessorRule::State)` if `judged` is set beside `fence` or beside
    /// [`Cause::OwnerLostUnfenced`]. Within one generation the
    /// layout stays fixed, the release stays set while the cause stays, the attempt is nondecreasing, and a prior `judged` requires a
    /// `judged` with the same `owner` and an equal or higher `attempts`. Within one attempt the phase is nondecreasing
    /// in the order `Open`, `Issued`, `Created`, and a recorded volume stays fixed. The hold clears exactly in the
    /// write that marks the receipt released. The cause changes from [`Cause::OwnerLostUnfenced`] to
    /// [`Cause::Loss`] in a write to an `Open`, unreleased receipt with neither receipt held: at the same attempt
    /// over an `Open` receipt and at the next attempt over a `Created` receipt.
    fn succeeds(&self, prior: &Self) -> Result<(), SuccessorRule> {
        let (next, old) = (&self.request, &prior.request);
        if next.namespace != old.namespace || next.shard != old.shard {
            return Err(SuccessorRule::Identity);
        }
        let both_marks =
            self.judged.is_some() && (self.fence.is_some() || self.cause != Cause::Loss);
        if next.generation < old.generation || !self.marks_created() || both_marks {
            return Err(SuccessorRule::State);
        }
        if next.generation > old.generation {
            return match self.follows(prior) {
                true => Ok(()),
                false => Err(SuccessorRule::State),
            };
        }
        if self.layout != prior.layout {
            return Err(SuccessorRule::Layout);
        }
        let unheld = prior.held && !self.held;
        let releases = self.released && !prior.released;
        let lowered = self.attempt < prior.attempt;
        let regressed = self.attempt == prior.attempt
            && match prior.phase {
                Phase::Created(_) => self.phase != prior.phase,
                phase => self.phase.rank() < phase.rank(),
            };
        let unmarked =
            self.attempt == prior.attempt && prior.fence.is_some() && self.fence != prior.fence;
        let unjudged = prior.judged.is_some_and(|stored| {
            (self.judged).is_none_or(|judged| {
                judged.owner != stored.owner || judged.attempts < stored.attempts
            })
        });
        let stepped = match prior.phase {
            Phase::Open => self.attempt == prior.attempt,
            Phase::Issued => false,
            Phase::Created(_) => prior.attempt.checked_add(1) == Some(self.attempt),
        };
        let ended = stepped
            && (prior.cause != Cause::Loss && self.cause == Cause::Loss)
            && self.phase == Phase::Open
            && !(prior.held || self.released)
            && (!self.held || (prior.released && self.judged == prior.judged));
        let kept =
            self.cause == prior.cause && (self.released || !prior.released) && unheld == releases;
        if lowered || regressed || unmarked || unjudged || !(kept || ended) {
            return Err(SuccessorRule::State);
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "loss_tests.rs"]
pub(crate) mod tests;
