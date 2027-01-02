//! [`SpdkDisk`], the driver over one attached controller: the attach, the submits, the picks and the stop.

use std::collections::BTreeSet;
use std::ffi::{CString, c_void};
use std::marker::PhantomData;
#[cfg(any(test, feature = "measure"))]
use std::mem::ManuallyDrop;
use std::path::Path;
use std::ptr::NonNull;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use spdk_sys as sys;
use sys::{
    spdk_nvme_reservation_acquire_action_SPDK_NVME_RESERVE_ACQUIRE as ACQUIRE,
    spdk_nvme_reservation_acquire_action_SPDK_NVME_RESERVE_PREEMPT as PREEMPT,
    spdk_nvme_reservation_acquire_action_SPDK_NVME_RESERVE_PREEMPT_ABORT as PREEMPT_ABORT,
    spdk_nvme_reservation_register_action_SPDK_NVME_RESERVE_REGISTER_KEY as REGISTER_KEY,
    spdk_nvme_reservation_register_action_SPDK_NVME_RESERVE_UNREGISTER_KEY as UNREGISTER_KEY,
    spdk_nvme_reservation_register_cptpl_SPDK_NVME_RESERVE_PTPL_NO_CHANGES as PTPL_UNCHANGED,
    spdk_nvme_reservation_type_SPDK_NVME_RESERVE_EXCLUSIVE_ACCESS as EXCLUSIVE_ACCESS,
};

use super::super::acceptance::{
    AcceptedIdentity, DeviceAcceptance, Mechanism, Provenance, Supply, SupplyVerdict,
    facts_hold_grown, mechanism,
};
#[cfg(any(test, kestrike_lab))]
use super::super::acceptance::{Exclusion, exclusion};
use super::super::disk::LossLatch;
use super::super::disk::{
    CommandToken, Completion, CompletionSink, Disk, DmaRange, FOLLOWING, QuiesceStatus,
    RefusalReason, SubmitRefusal,
};
use super::super::geometry::{DeviceGeometry, DeviceRange};
#[cfg(test)]
use super::super::identify::IDENTIFY_LEN;
use super::super::identify::{
    AttachFacts, AttachedIdentity, BlockWrite, IdentifyRaw, IdentifySnapshot, QueueGrant,
    ReadShare, TransferLimits,
};
use super::super::parts::{Cut, JOINS_FROM, Shares};
#[cfg(any(test, feature = "measure"))]
use super::super::pool::Buffer;
use super::super::profile::PersistenceProfile;
use super::super::reservation::{
    KEY_DATA_BYTES, ReservationCommand, ReservationLimits, check_report_identity,
};
use super::super::shape::AttachShape;
use super::super::status::{Classification, ControllerEvent, DeviceStatus};
use super::admin::AdminRequest;
use super::certify::{self, disable_proven};
use super::checks::{
    IdentityPart, disconnect_outcome, identity_matches, list_spares, namespace_listed,
    recorded_geometry, recorded_identity, recorded_namespace, refusal_for,
};
use super::completion_ring::{Ring, ring_bytes};
use super::connect::{Inspected, Within};
use super::holder::{Holder, SeatPhase, Sole};
use super::limits::{Limits, LimitsError, NamespaceFacts, Slice, completion_cap};
use super::native::{Native, Spdk};
use super::place::place;
use super::staging::{self, Held, Slots, Staging};
use super::statistics::{
    DeviceNotes, Grown, INSTANCE_STORE_PAGE, LOG_PAGE, PAGE_LEN, Shared, StatisticsFailure,
    StatisticsHandle, StatisticsReceipt, parse,
};
use crate::bind::{
    AttachAuthority, DEVICE_LOCKS, DeviceKind, DeviceLock, Host, MappingsError, NvmeBinding,
    OwnerLock,
};
use crate::failover::admission::AdmissionError;
use crate::native::{
    ArenaRegistration, DeviceLease, DeviceStopped, Kept, Readiness, RegistrationId, Unregistered,
    Watchdog,
};
use crate::soak::OwnUnregister;
use crate::storage::device::evidence::Pair;
use crate::storage::device::key::Exhid;

/// The canary's token, outside the command table's token space.
#[cfg(any(test, feature = "measure"))]
const CANARY: CommandToken = CommandToken::from_raw(u64::MAX);

#[path = "drive.rs"]
pub(super) mod drive;
#[cfg(any(test, kestrike_lab))]
#[path = "held.rs"]
pub(crate) mod held;

/// A running driver samples its controller's PCI removal flag once per `PICKS_PER_REMOVAL_READ` picks with room in
/// the sink.
pub(super) const PICKS_PER_REMOVAL_READ: u32 = 64;

/// `PICKS_BEFORE_REMOVAL_READ` counts the picks with room between successive removal reads.
const PICKS_BEFORE_REMOVAL_READ: u32 = PICKS_PER_REMOVAL_READ - 1;

/// A long write or read spans at most `LONG_PARTS` transfers.
pub(crate) const LONG_PARTS: u32 = 4;

/// Controller addresses a driver in this process attached. SPDK hands a
/// second connect to an attached controller the same controller, so a
/// second driver would share its queues and reset; attach refuses it.
/// `ATTACHED` tracks controller addresses with an active attachment in this process.
/// Under a layer whose [`Native::one_controller`] returns `true`, the set holds one address of that layer at a
/// time, the one `SOLE` names.
static ATTACHED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// For a layer whose [`Native::one_controller`] returns `true`, `SOLE` reserves the address from before the native
/// connect until [`release`] removes the reservation. `spdk_nvme_connect` to a PCIe address first visits each PCIe
/// controller the process has attached and fails every one whose PCI removal flag is set, and
/// `spdk_nvme_ctrlr_disconnect` returns `-ENXIO` for a controller failed that way without starting its disable.
/// The reservation keeps a second connect from sweeping the first controller during release.
static SOLE: Mutex<Option<String>> = Mutex::new(None);

pub(super) fn attached() -> std::sync::MutexGuard<'static, BTreeSet<String>> {
    ATTACHED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// `mark` returns `AlreadyAttached` if `ATTACHED` contains `address`. Otherwise, it returns `OtherController` if
/// `N::one_controller()` is `true` and `SOLE` holds an address.
fn mark<N: Native>(address: &str) -> Result<(), SpdkAttachError> {
    let mut held = attached();
    if held.contains(address) {
        return Err(SpdkAttachError::AlreadyAttached);
    }
    if N::one_controller() {
        let mut sole = SOLE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if sole.is_some() {
            return Err(SpdkAttachError::OtherController);
        }
        *sole = Some(address.to_owned());
    }
    held.insert(address.to_owned());
    Ok(())
}

/// Callers release the reservation when connect returns null and `N::kept_controllers()` equals its value from
/// before the connect, or when rollback or driver detach returns zero.
fn release(address: &str) {
    let mut held = attached();
    held.remove(address);
    let mut sole = SOLE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if sole.as_deref() == Some(address) {
        *sole = None;
    }
}

/// Whether a driver in this process holds the controller at `bdf`.
pub(super) fn address_attached(bdf: &str) -> bool {
    attached().contains(bdf)
}

fn address_held(lock: &OwnerLock) -> bool {
    lock.mappings()
        .ok()
        .and_then(|m| m.nvme)
        .is_some_and(|n| address_attached(&n.bdf))
}

/// How the driver attaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpdkConfig {
    /// Commands the driver may hold accepted; the effective depth may be lower.
    pub queue_depth: u32,
    pub queue_pairs: u32,
    /// The age, in microseconds and positive, past which SPDK reports a command to the driver's count; `None` registers no report.
    /// The report ends no command and stops no driver. A registration makes each poll of a queue pair that holds a command read the clock and that pair's oldest command.
    pub timeout_io_us: Option<u64>,
    /// Threshold for a slow admin command, in microseconds; positive.
    pub timeout_admin_us: u64,
    /// The part of the namespace the driver serves; `None` is the whole namespace.
    pub slice: Option<Slice>,
}

impl SpdkConfig {
    /// Whether every threshold and count given is positive.
    pub fn is_valid(&self) -> bool {
        self.queue_depth > 0
            && self.queue_pairs > 0
            && self.timeout_io_us != Some(0)
            && self.timeout_admin_us > 0
    }
}

/// Why attach refused. A refusal after a successful connect detaches the
/// controller once a register read shows CC.EN and CSTS.RDY clear, and frees
/// its address. When `timeout_admin_us` or the attach's deadline ends the wait
/// for that read, or SPDK refuses the detach, the
/// controller stays attached with no arena-backed queue and its address
/// marked attached, so no later driver in the process reaches it, and the
/// registration keeps a lease for it that nothing returns, so neither the
/// registration's undo nor the environment's finish runs under it.
/// A controller that `timeout_admin_us` or the deadline left attached can still be enabled.
/// If the native library retains the controller after a `Connect` refusal, the address stays
/// marked attached, the device lock stays held, and the registration retains a lease.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpdkAttachError {
    /// A timeout threshold or the depth is zero.
    Config,
    Authority(AdmissionError),
    /// The device is of a kind whose ownership mechanism is NVMe reservations and its controller reports CTRATT bit 0
    /// clear, so SPDK would select the short host-ID Report format.
    ExtendedReportUnsupported,
    /// The reservation share or Report buffer of a kind whose ownership mechanism is NVMe reservations exceeds the
    /// effective queue limits. Attach requires reservation limits for each such kind.
    ReservationLimits,
    /// The lock's directory holds no well-formed mappings file.
    Mappings,
    /// The mappings file was written on another instance or during another boot, or the host shows no instance and
    /// boot to hold it to: an ID's file cannot be read, a mount covers its lookup, or the thread's mount table
    /// cannot be read or fails its check.
    Stale,
    /// An earlier attach in this process connected to the recorded address.
    AlreadyAttached,
    /// The process already reserves another address for a layer whose `Native::one_controller` returns `true`.
    OtherController,
    /// The host-wide device lock of the recorded address is held elsewhere, or its directory refused the lock.
    DeviceLock(std::io::ErrorKind),
    /// This variant carries the overflow UID refusal from `DeviceLock::acquire`.
    OverflowUser(crate::bind::OverflowUserRefusal),
    /// SPDK could not parse the recorded address or connect to it.
    Connect,
    /// `IdentityPart` identifies the field where the record or live controller differs from the recorded identity,
    /// or, for `Namespace`, a recorded namespace ID that names no individual namespace, which every attach entry
    /// refuses ahead of its connect, or a recorded namespace that was unavailable or changed on the second read.
    Identity(IdentityPart),
    Limits(LimitsError),
    /// The recorded geometry is one that `recorded_geometry` refuses, which every attach entry refuses ahead of its
    /// connect, or the live geometry differs from the recorded geometry.
    Geometry,
    /// SPDK returned no namespace Identify data to copy.
    Capture,
    /// Attach returns the acceptance record when SPDK fails to allocate the I/O qpair.
    Qpair(Box<DeviceAcceptance>),
    /// Get Features read a host identifier other than the one the controller was connected with or, at an install
    /// on a withheld attachment, other than the one the install set.
    HostIdMismatch,
    /// A Host Identifier command left the host identifier unconfirmed; `HostIdFailure` records the cause.
    HostIdUnconfirmed(HostIdFailure),
    /// Attachment requires the recorded address's driver link to resolve to `vfio-pci`.
    KernelBinding,
    /// A recorded [`SupplyRefusal::NoMechanism`](super::super::SupplyRefusal::NoMechanism) stops attachment before Get Features and qpair creation.
    Unsupplied(Box<DeviceAcceptance>),
}

impl SpdkAttachError {
    pub(crate) fn of_device_lock(error: std::io::Error) -> Self {
        match crate::bind::OverflowUserRefusal::of(&error) {
            Some(refusal) => Self::OverflowUser(refusal),
            None => Self::DeviceLock(error.kind()),
        }
    }
}

/// The refusal's code as [`OpenReason`](crate::storage::OpenReason) writes it. An `Unsupplied` refusal then writes
/// its record on the lines that follow.
impl std::fmt::Display for SpdkAttachError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        crate::storage::volume::Coded::write_code(self, f)?;
        if let Self::Unsupplied(record) = self {
            write!(f, "\n{record}")?;
        }
        Ok(())
    }
}

/// Why a Host Identifier command left the host identifier unconfirmed: the attach-time Get Features, or the Set
/// Features or the Get Features of an install on a withheld attachment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostIdFailure {
    /// SPDK refused the submit with this result. A Host Identifier command on a driver that is not running, that
    /// holds an accepted command or another admin command of its own, or that holds a pair
    /// or an authority, is refused with `-ENXIO` ahead of SPDK, with no command
    /// sent.
    Submit(i32),
    /// An admin poll failed with this result.
    Poll(i32),
    /// The admin timeout expired while the command awaited completion.
    Timeout,
    /// The command completed with this error status word.
    Status(u16),
}

/// Why the startup canary failed; serve nothing after it.
#[cfg(any(test, feature = "measure"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanaryError {
    /// The registration is not the one that leased this device, has not
    /// verified every page, or the driver holds accepted commands.
    NotReady,
    /// The buffer is shorter than the read and its guard.
    Buffer,
    Refused(SubmitRefusal),
    /// No terminal arrived within the deadline; the buffer stays held by the
    /// device and the driver is gone.
    Timeout,
    /// The driver left `State::Running` before it observed the read's completion. It keeps the buffer allocated
    /// because the device may still write to it.
    Lost,
    Status(DeviceStatus),
    /// The device wrote outside the read's range.
    Guard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Running,
    /// The qpair or controller failed, or a terminal arrived outside a healthy poll; submits refuse `DeviceGone`.
    Gone(Option<i32>),
    /// Controller disable started; nothing is proven yet.
    Stopping,
    /// CC.EN and CSTS.RDY read zero and the qpair is freed.
    Stopped,
    /// Only in `Detached` can `Drop` free the slots, the log-page request and a kept Host Identifier request:
    /// detachment releases SPDK's references to each.
    Detached,
}

/// The raw controller configuration (CC) and status (CSTS) words one disable
/// step read, and whether they proved the stop: both reads valid, CC.EN = 0
/// and CSTS.RDY = 0. The proving read is the stop certificate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StopReport {
    pub(crate) cc: u32,
    pub(crate) csts: u32,
    pub(crate) proven: bool,
}

/// The scripted constructors install distinct handle addresses for the driver's controller, namespace, qpair and PCI device. A [`Native`] fixture treats these addresses as opaque handles.
#[cfg(test)]
pub(crate) const SCRIPTED_CTRLR: usize = 0x1000;
#[cfg(test)]
pub(crate) const SCRIPTED_NS: usize = 0x2000;
#[cfg(test)]
pub(crate) const SCRIPTED_QPAIR: usize = 0x3000;
#[cfg(test)]
pub(crate) const SCRIPTED_DEVICE: usize = 0x4000;

#[cfg(test)]
thread_local! {
    /// `FREED` counts the cleanup branches that driver drops ran on this thread: one for the staging slots, one for
    /// the log-page request and one for a kept Host Identifier request.
    pub(super) static FREED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(super) static ROLLBACK_FREED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// What a test reads from a driver while commands are outstanding.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DriverWitness {
    /// Commands SPDK accepted.
    pub(crate) accepted: usize,
    /// Terminals staged for accepted commands. An accepted command without
    /// one is a command the device may still read or write once a
    /// completion poll rang its doorbell.
    pub(crate) staged: usize,
    /// Staged terminals a healthy poll certified that await delivery.
    pub(crate) certified: usize,
    /// Callbacks that found a free or already staged record, or carried a null completion.
    pub(crate) strays: u64,
    /// The registers the latest disable read.
    pub(crate) stop: Option<StopReport>,
    /// Whether the driver still holds its registration's lease.
    pub(crate) leased: bool,
}

/// A request SPDK accepted stays allocated until the controller detached, because SPDK may still write its page or run its callback.
enum LogPage {
    None,
    /// SPDK accepted the command and its callback has not been observed. Its outcome is published with the
    /// receipt, which the consumption ahead of its submit returned; an abandonment that finds a request
    /// coalesced behind the command publishes the later consumption's receipt in its place.
    Outstanding(NonNull<AdminRequest<PAGE_LEN>>, StatisticsReceipt),
    /// The statistics page was published, and the driver's own read of the Changed Namespace List behind it is
    /// outstanding.
    Listing(NonNull<AdminRequest<PAGE_LEN>>),
    /// The command was outstanding when the driver left running.
    Abandoned(NonNull<AdminRequest<PAGE_LEN>>),
}

impl LogPage {
    fn request(&self) -> Option<NonNull<AdminRequest<PAGE_LEN>>> {
        match self {
            Self::None => None,
            Self::Outstanding(request, _) | Self::Listing(request) | Self::Abandoned(request) => {
                Some(*request)
            }
        }
    }
}

/// The SPDK NVMe driver. It is `!Send`, because SPDK's qpair belongs to the
/// thread that polls it, and borrows its owner lock for its life, so no bind
/// or release runs while it lives.
///
/// Dropping a driver that has not detached frees nothing native: the
/// controller, any qpair not yet freed, and the staging native callbacks
/// point into stay allocated, and the arena registration keeps its
/// unreturned lease. A detached driver frees its staging, any log-page
/// request and any Host Identifier request when dropped.
pub struct SpdkDisk<'l, N: Native = Spdk, H: Holder = Sole> {
    authority: Option<crate::failover::record::LocalRecord>,
    ctrlr: NonNull<sys::spdk_nvme_ctrlr>,
    ns: NonNull<sys::spdk_nvme_ns>,
    pairs: Box<[NonNull<sys::spdk_nvme_qpair>]>,
    /// `ring_memory` retains every completion ring from the attach, including rings for refused queue pairs. The
    /// controller may write to any ring until controller shutdown, so the driver frees the rings after detach.
    ring_memory: Vec<NonNull<sys::spdk_nvme_cpl>>,
    /// The most entries one completion poll takes.
    reaps: u32,
    turn: usize,
    lane: Option<(u32, u64)>,
    segments: u16,
    /// The controller's PCI device, which SPDK keeps allocated until the controller detaches.
    pci: NonNull<sys::spdk_pci_device>,
    /// The picks with room in their sink that remain before the next removal-flag read.
    picks_to_removal_read: u32,
    slots: Option<Slots>,
    limits: Limits,
    part: u32,
    read_part: u32,
    write_part: u32,
    /// Every read and write lands inside this part of the namespace, and `geometry` answers its length.
    slice: Slice,
    reservation_limits: Option<ReservationLimits>,
    /// Host ID and key of the own Report record.
    own: Option<Pair>,
    state: State,
    /// Each assignment of `State::Gone` to `state` is followed by a store of `true` to `loss` with `Ordering::Release`.
    loss: LossLatch,
    drained: bool,
    /// The data gate records the arena bounds after a successful canary, or at medium admission the bounds the
    /// reservation gate verified; a running driver refuses reads and writes `NotVerified` while it is `None`.
    registered: Option<(usize, usize)>,
    /// Set with the attach authority, and by the withheld attach ahead of one; a running driver refuses every read
    /// and write `NotVerified` while it holds,
    /// and the first gate pass for the own pair clears it through [`Disk::admit_medium`].
    medium_withheld: bool,
    /// The independent reservation gate records the verified arena bounds before fencing.
    reservation_registered: Option<(usize, usize)>,
    lease: Option<DeviceLease>,
    /// The registration that leased the device; its undo proof authorizes detach.
    registration: RegistrationId,
    /// That registration's readiness: while it is clear, every read, write and reservation command refuses
    /// `NotVerified`, whatever range the gates installed.
    ready: Readiness,
    address: String,
    /// The namespace whose EBS statistics page the driver reads.
    nsid: u32,
    /// The request flag, the receipts and the latest reading every [`StatisticsHandle`] shares.
    statistics: Arc<Shared>,
    log_page: LogPage,
    notes: DeviceNotes,
    /// A Host Identifier command that a poll failure or the admin timeout left outstanding: its request stays
    /// allocated until the controller detached, because SPDK may still run its callback.
    host_id: Option<NonNull<AdminRequest<16>>>,
    /// The registers the latest disable step read; `None` until a quiesce reads them.
    stop: Option<StopReport>,
    /// The first controller event observed; it ends the incarnation, so the driver turned gone with it.
    event: Option<ControllerEvent>,
    /// The attached device and the Identify data copied during attach.
    facts: AttachFacts,
    /// The record the attach formed from `facts`.
    acceptance: DeviceAcceptance,
    device: Option<DeviceLock>,
    /// A pause the next quiesce takes after the disable started and before it reads the registers.
    #[cfg(test)]
    stall: Option<Box<dyn FnOnce()>>,
    holder: H,
    _lock: PhantomData<&'l OwnerLock>,
    _owner_thread: PhantomData<*mut ()>,
    _native: PhantomData<N>,
}

impl<N: Native, H: Holder> std::fmt::Debug for SpdkDisk<'_, N, H> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SpdkDisk")
            .field("limits", &self.limits)
            .field("state", &self.state)
            .field("stop", &self.stop)
            .finish_non_exhaustive()
    }
}

impl<N: Native, H: Holder> Drop for SpdkDisk<'_, N, H> {
    fn drop(&mut self) {
        if self.state != State::Detached {
            // When `H::DRIVER` is true and the controller remains attached, the kernel holds the device lock until
            // process exit closes the descriptor.
            if let Some(device) = self.device.take().filter(|_| H::DRIVER) {
                std::mem::forget(device);
            }
            if let Some(lease) = self.lease.take().filter(|_| !H::DRIVER) {
                self.holder.left(lease);
            }
            if !H::DRIVER
                && self.state == State::Stopped
                && let Some(slots) = self.slots.take()
            {
                // SAFETY: Freeing `slots` requires the lent driver to have exclusive access to the cell.
                unsafe { slots.free() };
            }
            return;
        }
        if let Some(slots) = self.slots.take() {
            // SAFETY: the controller detached, so SPDK holds no callback argument into the slots.
            unsafe { slots.free() };
            #[cfg(test)]
            FREED.set(FREED.get() + 1);
        }
        if let Some(request) = self.log_page.request() {
            // SAFETY: the controller detached, so SPDK holds no reference to the request, which `serve_statistics` allocated with `Box`.
            drop(unsafe { Box::from_raw(request.as_ptr()) });
            #[cfg(test)]
            FREED.set(FREED.get() + 1);
        }
        if let Some(request) = self.host_id.take() {
            // SAFETY: the controller detached, so SPDK holds no reference to the request, which `host_id_command` allocated with `Box`.
            drop(unsafe { Box::from_raw(request.as_ptr()) });
            #[cfg(test)]
            FREED.set(FREED.get() + 1);
        }
        for ring in self.ring_memory.drain(..) {
            // SAFETY: `ring` is a live allocation of `N::completion_ring`, and the controller is detached.
            unsafe { N::free_completion_ring(ring) };
        }
    }
}

fn reserves(kind: DeviceKind, pci: (u16, u16)) -> bool {
    mechanism(kind, pci, Supply::Ownership) == Some(Mechanism::NvmeReservations)
}

fn sent(kind: DeviceKind, pci: (u16, u16), own: Option<Pair>) -> Option<Exhid> {
    own.filter(|_| reserves(kind, pci)).map(|own| own.exhid)
}

struct Custody<'a> {
    device: Option<DeviceLock>,
    address: &'a str,
}

impl Drop for Custody<'_> {
    fn drop(&mut self) {
        if let Some(device) = self.device.take()
            && attached().contains(self.address)
        {
            std::mem::forget(device);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Data {
    Read,
    Write,
}

fn refusal(reason: RefusalReason, code: Option<i32>) -> SubmitRefusal {
    SubmitRefusal { reason, code }
}

/// Whether `memory` lies in the arena backing at `base` with `extent` bytes:
/// its offset places it at the backing's base and it ends within the extent.
fn within((base, extent): (usize, usize), memory: DmaRange) -> bool {
    let start = memory.addr().as_ptr().addr();
    start.checked_sub(memory.offset()) == Some(base)
        && memory
            .offset()
            .checked_add(memory.byte_len() as usize)
            .is_some_and(|end| end <= extent)
}

impl<'l, N: Native> SpdkDisk<'l, N> {
    /// Authenticates the assignment and reads the local record the fresh path
    /// persisted, writing nothing and refusing an absent, invalid or differently
    /// bound record, before connecting; then checks Identify and geometry, forms
    /// the [`DeviceAcceptance`] record, confirms by Get Features that the
    /// controller holds the record's host ID, and reads the namespace again
    /// from SPDK's cache, refusing one whose cached state changed, before
    /// allocating the qpair.
    ///
    /// A present record does not by itself authorize a connect. After a fresh
    /// first acquisition, the caller attaches only after its `E`
    /// compare-and-swap succeeds with an acknowledgment; restarts use
    /// [`attach_restart`](Self::attach_restart).
    ///
    /// Each Report applies the own-record validation performed by
    /// [`check_own_record`](crate::storage::check_own_record), which locates
    /// the own record by host ID and key: a second record with the own host
    /// ID, or the own host ID under another key, withholds the Report's bytes
    /// from `CommandTable::reservation_report`.
    /// An absent own entry passes because it is legal before Register.
    ///
    /// The attached driver admits reservation commands that name the
    /// authority's key and pair and encode their payload, and refuses every
    /// read and write `NotVerified` until a gate pass for the own pair admits
    /// them ([`Disk::admit_medium`]): the fresh fencer's before its write of
    /// the activation unit, or the volume's.
    ///
    /// The driver reads the namespace ahead of the queue pairs and assumes that
    /// the library's copy stays so while it makes them
    /// ([`Native::alloc_io_qpair`]). It compares the copy again behind its next
    /// admin poll alone, which [`Disk::service`] makes for a statistics
    /// request, and the holder of a lent drive makes none ahead of its stop.
    ///
    /// `metadata` confirms the instance ID and availability zone the
    /// assignment names, and that confirmation is as strong as the provider:
    /// a production caller passes the instance metadata service.
    pub fn attach(
        host: &Host,
        lock: &'l OwnerLock,
        metadata: &dyn crate::bind::Metadata,
        registration: &mut ArenaRegistration<'_>,
        config: SpdkConfig,
        reservation_limits: ReservationLimits,
    ) -> Result<Self, SpdkAttachError> {
        Self::attach_admitted(
            host,
            lock,
            metadata,
            registration,
            config,
            (Some(reservation_limits), None, None),
            Rule::Serving,
        )
    }

    /// `attach_mapped` requires admission to match `mapped` and applies [`Rule::Soak`] to single-reach entries.
    pub fn attach_mapped(
        host: &Host,
        lock: &'l OwnerLock,
        metadata: &dyn crate::bind::Metadata,
        registration: &mut ArenaRegistration<'_>,
        config: SpdkConfig,
        (reservation_limits, mapped, claim): (
            Option<ReservationLimits>,
            &NvmeBinding,
            Option<DeviceClaim>,
        ),
    ) -> Result<Self, SpdkAttachError> {
        Self::attach_admitted(
            host,
            lock,
            metadata,
            registration,
            config,
            (reservation_limits, Some(mapped), claim),
            Rule::Soak,
        )
    }

    fn attach_admitted(
        host: &Host,
        lock: &'l OwnerLock,
        metadata: &dyn crate::bind::Metadata,
        registration: &mut ArenaRegistration<'_>,
        config: SpdkConfig,
        (reservation_limits, expected, claim): (
            Option<ReservationLimits>,
            Option<&NvmeBinding>,
            Option<DeviceClaim>,
        ),
        rule: Rule,
    ) -> Result<Self, SpdkAttachError> {
        if !config.is_valid() {
            return Err(SpdkAttachError::Config);
        }
        if address_held(lock) {
            return Err(SpdkAttachError::AlreadyAttached);
        }
        let limited = reservation_limits.is_some();
        let authority = fresh_authority(host, lock, metadata, expected, limited, rule)?;
        Self::connect_admitted(
            host,
            lock,
            registration,
            config,
            authority,
            (reservation_limits, claim),
        )
    }

    /// The restart path connects using the caller-supplied `record`, which must have passed the restart sequence's
    /// store-record checks and step 2 binding check, and that names the mapped volume and the running instance.
    pub fn attach_restart(
        host: &Host,
        lock: &'l OwnerLock,
        registration: &mut ArenaRegistration<'_>,
        config: SpdkConfig,
        record: crate::failover::record::LocalRecord,
        reservation_limits: ReservationLimits,
    ) -> Result<Self, SpdkAttachError> {
        Self::restart_reaching(
            host,
            lock,
            registration,
            config,
            (record, None),
            reservation_limits,
        )
    }

    /// [`attach_restart`](Self::attach_restart) for a single-reach restart whose shard record holds `reach`.
    ///
    /// # Errors
    ///
    /// In this order: `SpdkAttachError::Authority(AdmissionError::Binding)` for a shared `reach`;
    /// `SpdkAttachError::Config` for an invalid `config`; `SpdkAttachError::AlreadyAttached` when a driver of this
    /// process holds the mapped address; the refusals of
    /// [`OwnerLock::restart_authority`](crate::bind::OwnerLock::restart_authority) over `record`, in its order, as
    /// `SpdkAttachError::Stale` for a host that shows no instance and boot and for a mappings file of another
    /// instance or boot, `SpdkAttachError::Mappings` for unreadable mappings, and `SpdkAttachError::Authority`
    /// for the rest;
    /// `SpdkAttachError::Authority(AdmissionError::Binding)` when the mappings hold another entry than `built`, and
    /// when `identity_reach` classifies `built` as another reach than `reach` or the build attaches no device of its
    /// kind; `SpdkAttachError::Identity(IdentityPart::Namespace)` for a namespace ID of 0 or 0xFFFFFFFF; then the
    /// connect's checks that `attach_restart` shares (`Mappings`, `Stale`, `Identity(IdentityPart::Record)`,
    /// `Authority(AdmissionError::Binding)` for a changed reread, `Identity` for the recorded identity,
    /// `Identity(IdentityPart::Namespace)` for a recorded namespace ID that names no individual namespace, `Geometry`
    /// for a recorded geometry that `recorded_geometry` refuses, `KernelBinding`), each ahead of the device lock; then
    /// the lock's, `Connect` for an address the transport parse refuses, `AlreadyAttached`, and the native connect's.
    pub fn attach_single_restart(
        host: &Host,
        lock: &'l OwnerLock,
        registration: &mut ArenaRegistration<'_>,
        config: SpdkConfig,
        (record, reach, built): (
            crate::failover::record::LocalRecord,
            crate::storage::device::Reach,
            &NvmeBinding,
        ),
        reservation_limits: ReservationLimits,
    ) -> Result<Self, SpdkAttachError> {
        if reach == crate::storage::device::Reach::Shared {
            return Err(SpdkAttachError::Authority(AdmissionError::Binding));
        }
        let held = (record, Some((reach, built)));
        Self::restart_reaching(host, lock, registration, config, held, reservation_limits)
    }

    pub(crate) fn attach_single_fresh(
        host: &Host,
        lock: &'l OwnerLock,
        metadata: &dyn crate::bind::Metadata,
        registration: &mut ArenaRegistration<'_>,
        config: SpdkConfig,
        (admitted, reach): (AttachAuthority, crate::storage::device::Reach),
        reservation_limits: ReservationLimits,
    ) -> Result<Self, SpdkAttachError> {
        if !config.is_valid() {
            return Err(SpdkAttachError::Config);
        }
        let authority = single_authority(host, lock, metadata, (admitted, reach), None)?;
        Self::connect_admitted(
            host,
            lock,
            registration,
            config,
            authority,
            (Some(reservation_limits), None),
        )
    }

    fn restart_reaching(
        host: &Host,
        lock: &'l OwnerLock,
        registration: &mut ArenaRegistration<'_>,
        config: SpdkConfig,
        (record, single): (
            crate::failover::record::LocalRecord,
            Option<(crate::storage::device::Reach, &NvmeBinding)>,
        ),
        reservation_limits: ReservationLimits,
    ) -> Result<Self, SpdkAttachError> {
        if !config.is_valid() {
            return Err(SpdkAttachError::Config);
        }
        if address_held(lock) {
            return Err(SpdkAttachError::AlreadyAttached);
        }
        let authority = restart_authority(host, lock, record, single)?;
        #[cfg(test)]
        if let Some(step) = BETWEEN_RESTART_READS.take() {
            step();
        }
        Self::connect_admitted(
            host,
            lock,
            registration,
            config,
            authority,
            (Some(reservation_limits), None),
        )
    }

    fn connect_admitted(
        host: &Host,
        lock: &'l OwnerLock,
        registration: &mut ArenaRegistration<'_>,
        config: SpdkConfig,
        authority: AttachAuthority,
        (reservation_limits, claim): (Option<ReservationLimits>, Option<DeviceClaim>),
    ) -> Result<Self, SpdkAttachError> {
        let mut disk = Self::connect_locked(
            host,
            lock,
            registration,
            config,
            Checked::Mapped(&authority),
            (reservation_limits, claim, None),
        )?;
        disk.install_authority(authority.into_record());
        Ok(disk)
    }

    pub fn acceptance(&self) -> &DeviceAcceptance {
        &self.acceptance
    }

    /// The inspection's attach under `within`, the phase's deadline and the place of the lock's share. `claim` is
    /// the claim the caller took ahead of its environment, where it took one: the attach then connects under that
    /// lock; with none it takes the device lock itself.
    pub(crate) fn inspect_within(
        host: &Host,
        lock: &'l OwnerLock,
        registration: &mut ArenaRegistration<'_>,
        config: SpdkConfig,
        (provenance, nvme): (Provenance<'_>, &NvmeBinding),
        limits: ReservationLimits,
        (within, claim): (Within<'_>, Option<DeviceClaim>),
    ) -> Result<Inspected<'l, N>, SpdkAttachError> {
        let read = Checked::Read {
            instance: provenance.instance,
            boot: provenance.boot,
            nvme,
        };
        let claimed = (Some(limits), claim, Some(within));
        Self::connect_locked(host, lock, registration, config, read, claimed).map(Inspected::new)
    }

    #[cfg(test)]
    pub(crate) fn inspect(
        host: &Host,
        lock: &'l OwnerLock,
        registration: &mut ArenaRegistration<'_>,
        config: SpdkConfig,
        provenance: Provenance<'_>,
        nvme: &NvmeBinding,
        limits: ReservationLimits,
    ) -> Result<Inspected<'l, N>, SpdkAttachError> {
        let read = Checked::Read {
            instance: provenance.instance,
            boot: provenance.boot,
            nvme,
        };
        let claimed = (Some(limits), None, None);
        Self::connect_locked(host, lock, registration, config, read, claimed).map(Inspected::new)
    }

    #[cfg(any(test, feature = "measure"))]
    pub(crate) fn attach_without_authority(
        host: &Host,
        lock: &'l OwnerLock,
        registration: &mut ArenaRegistration<'_>,
        config: SpdkConfig,
        own: Pair,
        limits: ReservationLimits,
    ) -> Result<Self, SpdkAttachError> {
        let held = Checked::Unchecked(own);
        let claimed = (Some(limits), None, None);
        Self::connect_locked(host, lock, registration, config, held, claimed)
    }

    /// `connect_locked` connects the controller that the locked mappings file records. With
    /// `Checked::Mapped`, the caller supplies the mapped device entry its admission checked. If the device entry of
    /// this second read differs from that entry in any field, `connect_locked` returns
    /// `SpdkAttachError::Authority(AdmissionError::Binding)` before taking the device lock or connecting, so the
    /// check and the connect use one device entry. Between the file's read and that comparison stand two refusals,
    /// in this order: `Stale`, as the next paragraph states it, for a file that names another instance or boot and
    /// for a host that shows no pair, and `SpdkAttachError::Identity(IdentityPart::Record)` for a file that holds
    /// no device entry.
    ///
    /// `connect_locked` holds the file to the running host by the instance and boot the binder stamps
    /// (`Host::shown_instance_and_boot`). Ahead of the device lock it takes and of the connect, it returns `Stale`
    /// where the file names another instance or boot and where the host shows no such pair: an ID's file cannot be
    /// read, a mount covers its lookup, or the thread's mount table cannot be read or fails its check. With
    /// `Checked::Read` the comparison with the caller's earlier read stands ahead of that: a file whose instance,
    /// boot or device entry differs from it returns `SpdkAttachError::Authority(AdmissionError::Binding)`.
    ///
    /// Behind those checks of the file, [`connect_entry`](Self::connect_entry) refuses the entry's recorded identity,
    /// its recorded namespace ID and its recorded geometry, in that order, ahead of the kernel-binding check, the
    /// device lock it takes and the connect.
    fn connect_locked(
        host: &Host,
        lock: &'l OwnerLock,
        registration: &mut ArenaRegistration<'_>,
        config: SpdkConfig,
        checked: Checked<'_>,
        (reservation_limits, claim, within): (
            Option<ReservationLimits>,
            Option<DeviceClaim>,
            Option<Within<'_>>,
        ),
    ) -> Result<Self, SpdkAttachError> {
        if !config.is_valid() {
            return Err(SpdkAttachError::Config);
        }
        let (binding, recorded) = &Self::current_entry(host, lock, checked)?;
        let claimed = (reservation_limits, claim, within);
        Self::connect_entry(
            host,
            lock,
            registration,
            config,
            (checked, binding, *recorded),
            claimed,
        )
    }

    /// The device entry of the locked mappings file, once the file passed the checks of a connect: the read
    /// `checked` supplies, where it supplies one; the host's instance and boot; and the presence of a device entry,
    /// which for `Checked::Mapped` equals the admitted entry in every field. The install on a withheld attachment
    /// runs these checks through this function, so it and the connect hold the file to the running host by one
    /// piece of code. `current_entry` returns the entry and the controller's mark from one read of the file.
    ///
    /// # Errors
    ///
    /// In this order: `Mappings` for an unreadable file; `Authority(AdmissionError::Binding)` for a file that
    /// differs from a `Checked::Read`; `Stale` for another instance or boot, or a host whose identity is unreadable;
    /// `Identity(IdentityPart::Record)` for a file with no device entry; `Authority(AdmissionError::Binding)` for an
    /// entry that differs from a `Checked::Mapped`.
    fn current_entry(
        host: &Host,
        lock: &OwnerLock,
        checked: Checked<'_>,
    ) -> Result<(NvmeBinding, Option<crate::bind::InstanceMark>), SpdkAttachError> {
        let mappings = lock.mappings().map_err(|_| SpdkAttachError::Mappings)?;
        if let Checked::Read {
            instance,
            boot,
            nvme,
        } = checked
            && (mappings.instance != instance
                || mappings.boot != boot
                || mappings.nvme.as_ref() != Some(nvme))
        {
            return Err(SpdkAttachError::Authority(AdmissionError::Binding));
        }
        let (instance, boot) = host
            .shown_instance_and_boot()
            .ok_or(SpdkAttachError::Stale)?;
        mappings
            .check_current(&instance, &boot)
            .map_err(|_| SpdkAttachError::Stale)?;
        let binding =
            (mappings.nvme.as_ref()).ok_or(SpdkAttachError::Identity(IdentityPart::Record))?;
        if let Checked::Mapped(admitted) = checked
            && admitted.mapped() != binding
        {
            return Err(SpdkAttachError::Authority(AdmissionError::Binding));
        }
        Ok((binding.clone(), mappings.marks.nvme))
    }

    /// Connects the controller of `binding`, the device entry [`current_entry`](Self::current_entry) returned for
    /// `checked`, under the entry's device lock. Under that lock and ahead of the connect it holds the PCI pair
    /// the host reads at the entry's address to the recorded pair and refuses another, or none, with
    /// `Identity(IdentityPart::Pci)`: the connect resets the function, so a device that took the recorded
    /// address is refused before it is touched. The checks of the controller's identity behind the connect stay.
    ///
    /// The environment a registration borrows was initialized over the recorded address ahead of this call, so
    /// that sentence holds for a caller that took its [`DeviceClaim`] ahead of its environment and passes it
    /// here: the bound soak, the acceptance step, and a caller's stage of the bring-up that claims. For a caller
    /// that claims nothing ahead of its environment, the lock taken here and the look under it stand ahead of the
    /// connect alone.
    ///
    /// Ahead of the kernel-binding check and of the device lock, `connect_entry` judges the record alone, in this
    /// order: `Identity` for a recorded identity that `recorded_identity` refuses, `Identity(IdentityPart::Namespace)`
    /// for a recorded namespace ID that names no individual namespace, and `Geometry` for a recorded geometry that
    /// `recorded_geometry` refuses. Such an entry costs no device lock taken here, no attached address, no connect
    /// and no lease. Where the caller hands its claim in, these refusals stand behind the claim that caller took and
    /// ahead of the connect. The configure step's namespace lookup and its `Limits` and `Geometry` refusals judge the
    /// live controller behind the connect, and stay.
    fn connect_entry(
        host: &Host,
        _lock: &'l OwnerLock,
        registration: &mut ArenaRegistration<'_>,
        config: SpdkConfig,
        (checked, binding, recorded): (
            Checked<'_>,
            &NvmeBinding,
            Option<crate::bind::InstanceMark>,
        ),
        (reservation_limits, claim, mut within): (
            Option<ReservationLimits>,
            Option<DeviceClaim>,
            Option<Within<'_>>,
        ),
    ) -> Result<Self, SpdkAttachError> {
        let expected = recorded_identity(binding).map_err(SpdkAttachError::Identity)?;
        recorded_namespace(binding).map_err(SpdkAttachError::Identity)?;
        if !recorded_geometry(binding) {
            return Err(SpdkAttachError::Geometry);
        }
        if host.driver(&binding.bdf).as_deref() != Some(crate::bind::VFIO) {
            return Err(SpdkAttachError::KernelBinding);
        }
        let deadline = within.as_ref().map(|within| within.deadline);
        super::connect::admit_within(
            deadline,
            "the attach outlived its deadline ahead of its device lock",
        );
        let device = match claim {
            None => DeviceClaim::acquire_marked(host, binding, recorded)?.lock,
            Some(claim)
                if claim.bdf == binding.bdf
                    && claim.dir == host.under_root(Path::new(DEVICE_LOCKS))
                    && (recorded.is_none() || claim.mark == recorded) =>
            {
                claim.lock
            }
            Some(_) => return Err(SpdkAttachError::Authority(AdmissionError::Binding)),
        };
        // The recorded address must still hold the recorded device. The host's pair is read under the device
        // lock and ahead of the connect, which resets the function: the identity checks behind the connect
        // cannot undo a reset of another device that took the address.
        let live = host.pci_id(&binding.bdf);
        if live != Some(binding.pci) {
            return Err(SpdkAttachError::Identity(IdentityPart::Pci { read: live }));
        }
        if recorded.is_some_and(|recorded| host.instance_mark(&binding.bdf) != Some(recorded)) {
            return Err(SpdkAttachError::Identity(IdentityPart::Instance));
        }
        if let Some(within) = &mut within {
            let share = device.share().map_err(SpdkAttachError::of_device_lock)?;
            *within.claim = Some(share);
        }
        let address = CString::new(format!("trtype:PCIe traddr:{}", binding.bdf))
            .map_err(|_| SpdkAttachError::Connect)?;
        let mut trid = sys::spdk_nvme_transport_id::default();
        // SAFETY: `trid` is a valid structure and `address` a C string.
        if unsafe { sys::spdk_nvme_transport_id_parse(&mut trid, address.as_ptr()) } != 0 {
            return Err(SpdkAttachError::Connect);
        }
        mark::<N>(&binding.bdf)?;
        let mut custody = Custody {
            device: Some(device),
            address: &binding.bdf,
        };
        let mut opts = sys::spdk_nvme_ctrlr_opts::default();
        let own = checked.own();
        let sent = sent(binding.kind, binding.pci, own);
        let kept = N::kept_controllers();
        // SAFETY: `trid` and `opts` are valid, sized structures. `registration` borrows the process's one
        // environment, which stays on the thread that initialized it, so every connect runs on that thread. The held
        // device lock and the address just inserted into the attached set keep every other cooperating attach of
        // this address, in this process or another, from connecting to it while this driver lives. Setting fields of
        // the options `connect_options` filled keeps `opts` a valid, fully sized structure for the connect.
        // When `N::one_controller()` returns `true`, `SOLE` reserves this address before the native connect and holds
        // it until `release`.
        let ctrlr = unsafe {
            N::connect_options(&mut opts, sent.map(Exhid::bytes));
            if let Some(entries) = asked_entries(binding.kind) {
                opts.io_queue_size = entries;
            }
            // `disable_read_changed_ns_list_log_page` at 1 makes SPDK's handler of a Namespace Attribute Changed notice
            // skip its Get Log Page of the Changed Namespace List, whose late completion the pinned release copies into
            // a list it freed; the handler still reads the active list and the namespaces again. The option holds for
            // the life of every connection this function makes. SPDK leaves the list unread, so a notice stays uncleared,
            // and the NVMe base specification (2.0c, section 5.2) has the controller report an uncleared notice at most
            // once, until the driver's own read of the list behind a statistics page clears it (`read_changed_list`).
            opts.disable_read_changed_ns_list_log_page = 1;
            opts.transport_retry_count = 0;
            opts.keep_alive_timeout_ms = 0;
            super::connect::admit_within(
                deadline,
                "the attach outlived its deadline ahead of its connect",
            );
            NonNull::new(N::connect(&trid, &opts))
        };
        super::connect::admit_within(deadline, "the attach outlived its deadline at its connect");
        let Some(ctrlr) = ctrlr else {
            if N::kept_controllers() == kept {
                release(&binding.bdf);
            } else {
                // The library retained a controller during the failed connect. The address stays in the
                // attached set, so `custody` keeps the device lock held, and the registration counts a
                // permanent lease for the retained controller.
                let lease = registration.device_attached();
                registration.device_kept(lease, Kept::Unproven);
            }
            return Err(SpdkAttachError::Connect);
        };
        // SAFETY: the controller is connected with `disable_read_changed_ns_list_log_page` at 1, no qpair or callback is registered on it yet, its address is marked attached, and `_lock` is borrowed for `'l`, so no bind or release runs while the driver lives.
        let mut disk = unsafe {
            Self::configured(
                ctrlr,
                binding.kind,
                &expected,
                config,
                reservation_limits,
                own,
                (registration, deadline),
            )
        }?;
        if let Some(device) = custody.device.take() {
            disk.hold(device);
        }
        Ok(disk)
    }
}

/// Why the install on a withheld attachment refused: the controller read not ready or stopped running, or a
/// check failed as the connect's readiness names it. The connect's result carries the driver beside either.
#[cfg(any(test, kestrike_lab))]
pub(super) enum InstallRefusal {
    Controller,
    Unready(super::connect::Unready),
}

/// The withheld attach and the install of an authority on it, for the handle of the `withheld` module, which
/// states the invariants: the attach connects under no pair and withholds the medium, and the install is the one
/// place beside [`connect_admitted`](SpdkDisk::connect_admitted) that gives a driver an authority, behind the
/// admission the standing attach runs.
#[cfg(any(test, kestrike_lab))]
impl<'l, N: Native> SpdkDisk<'l, N> {
    /// Connects the controller of the device entry `inventory` records, through [`connect_locked`] as an inspection
    /// does: the locked mappings file must equal `inventory` in its instance, its boot and its device entry and be
    /// current for the host, and the connect's options carry both host identifiers zero. The returned driver holds
    /// no authority and no pair, and withholds every read and write.
    ///
    /// The attach stands ahead of the tenure's admission, so it connects only under `claim`, the claim that holds
    /// the function to the instance the entry's bind bound ([`BoundClaim::acquire`]). Its caller took that claim
    /// ahead of the environment's initialization, so the device lock is held from the looks at the PCI pair and
    /// at the mark through the connect.
    ///
    /// # Errors
    ///
    /// `Identity(IdentityPart::Record)` for an inventory with no device entry and
    /// `Authority(AdmissionError::Binding)` for an entry of a kind whose ownership mechanism is not NVMe
    /// reservations, both ahead of every native call; then the refusals of [`connect_locked`], among them, behind
    /// `claim` and ahead of the connect, `Identity(IdentityPart::Namespace)` and `Geometry` for an entry whose
    /// recorded namespace ID or recorded geometry the driver's rules refuse, and
    /// `Authority(AdmissionError::Binding)` for a claim of another address or of another lock directory.
    ///
    /// [`connect_locked`]: Self::connect_locked
    pub(super) fn attach_withheld(
        host: &Host,
        lock: &'l OwnerLock,
        registration: &mut ArenaRegistration<'_>,
        config: SpdkConfig,
        inventory: &crate::bind::Mappings,
        (limits, claim): (ReservationLimits, BoundClaim),
    ) -> Result<Self, SpdkAttachError> {
        let nvme =
            (inventory.nvme.as_ref()).ok_or(SpdkAttachError::Identity(IdentityPart::Record))?;
        if !reserves(nvme.kind, nvme.pci)
            && !crate::storage::device::serves_kind(nvme.kind, nvme.pci)
        {
            return Err(SpdkAttachError::Authority(AdmissionError::Binding));
        }
        let read = Checked::Read {
            instance: &inventory.instance,
            boot: &inventory.boot,
            nvme,
        };
        let claimed = (Some(limits), Some(claim.0), None);
        if !config.is_valid() {
            return Err(SpdkAttachError::Config);
        }
        let (binding, recorded) = &Self::current_entry(host, lock, read)?;
        if recorded.is_none() {
            return Err(SpdkAttachError::Identity(IdentityPart::Unmarked));
        }
        let entry = (read, binding, *recorded);
        let mut disk = Self::connect_entry(host, lock, registration, config, entry, claimed)?;
        disk.medium_withheld = true;
        Ok(disk)
    }

    /// Installs `authority` on this driver, which [`attach_withheld`](Self::attach_withheld) connected for `entry`
    /// under `config` and leased from `registration`, and returns the authority's pair. `authority` is what the
    /// standing admission of the caller's path formed ([`restart_authority`] or [`fresh_authority`]).
    ///
    /// In order: the locked mappings file's checks for the admitted entry
    /// ([`current_entry`](Self::current_entry)), and that entry's equality with `entry` in every field; the
    /// controller's readiness; the registration, which must be the one that leased the device, verified, with the
    /// range [`record_range`](Self::record_range) recorded; the controller's identity, the namespace, the geometry
    /// and the limits ([`revalidate`](Self::revalidate)); the Set Features of the pair's extended host identifier
    /// and the Get Features that confirms it; the second [`revalidate`](Self::revalidate), behind the admin polls
    /// of those two commands; and the controller's readiness once more, read behind those
    /// commands, which a driver that left the running state does not pass. Each of the two readiness samples is the
    /// one the single-reach statement takes: the registers read CC.EN and CSTS.RDY set and CSTS.CFS clear, and the
    /// library's failure flag is clear, on a running driver. The standing connect's readiness sample takes the
    /// same one. [`ready`](Self::ready), which
    /// the reservation path reads, does not read the fatal status and is not the install's sample. Only then the driver takes the authority, its pair
    /// and the closed medium gate of an attach under an authority. A refusal leaves the driver without authority
    /// and pair, with the medium withheld.
    ///
    /// # Errors
    ///
    /// `Unready(Unready::Install(_))` with the mappings checks' refusal,
    /// `Authority(AdmissionError::Binding)` for another entry than `entry` and for an entry whose kind sends no
    /// host identifier, which the withheld attach refuses ahead of its connect, a refusal of
    /// [`revalidate`](Self::revalidate), `HostIdUnconfirmed` with the failure of either Host Identifier command,
    /// or `HostIdMismatch` for a controller that returns another identifier than the one set; `Controller` for a
    /// controller whose registers read CC.EN or CSTS.RDY clear or CSTS.CFS set, or whose failure flag is set,
    /// ahead of the two commands or behind the confirming
    /// Get Features, or that left the running state under either command: a controller that fails under the Set
    /// Features turns the driver gone, and the install answers `Controller` with no Get Features sent.
    /// `Unready(Unready::Reservations(_))` with `NotVerified` for the registration.
    pub(super) fn install(
        &mut self,
        host: &Host,
        lock: &OwnerLock,
        registration: &ArenaRegistration<'_>,
        (entry, config): (&NvmeBinding, SpdkConfig),
        (authority, form): (AttachAuthority, Exclusion),
    ) -> Result<Pair, InstallRefusal> {
        use super::connect::Unready;
        debug_assert!(self.authority.is_none() && self.own.is_none() && self.medium_withheld);
        debug_assert_eq!(self.address, entry.bdf);
        let install = |error| InstallRefusal::Unready(Unready::Install(error));
        let (current, _) =
            Self::current_entry(host, lock, Checked::Mapped(&authority)).map_err(install)?;
        if &current != entry {
            return Err(install(SpdkAttachError::Authority(AdmissionError::Binding)));
        }
        if !self.reach_ready() {
            return Err(InstallRefusal::Controller);
        }
        let verified = registration.id() == self.registration
            && registration.is_ready()
            && self.reservation_registered == Some(registration.range());
        if !verified {
            let unverified = refusal(RefusalReason::NotVerified, None);
            return Err(InstallRefusal::Unready(Unready::Reservations(unverified)));
        }
        self.revalidate(entry, config.queue_depth)
            .map_err(install)?;
        let stated = config.slice.unwrap_or(Slice::whole(self.limits.capacity));
        if stated != self.slice {
            return Err(install(SpdkAttachError::Identity(IdentityPart::Namespace)));
        }
        if exclusion(entry.kind.name(), entry.pci) != Some(form) {
            return Err(install(SpdkAttachError::Authority(AdmissionError::Binding)));
        }
        let own = authority.pair();
        if let Some(exhid) = sent(entry.kind, entry.pci, Some(own)) {
            let timeout = Duration::from_micros(config.timeout_admin_us);
            let unconfirmed = |failure| install(SpdkAttachError::HostIdUnconfirmed(failure));
            self.host_id_command(Some(exhid.bytes()), timeout)
                .map_err(unconfirmed)?;
            if self.state != State::Running {
                return Err(InstallRefusal::Controller);
            }
            let held = self.host_id_command(None, timeout).map_err(unconfirmed)?;
            if held != exhid.bytes() {
                return Err(install(SpdkAttachError::HostIdMismatch));
            }
            self.revalidate(entry, config.queue_depth)
                .map_err(install)?;
            if !self.reach_ready() {
                return Err(InstallRefusal::Controller);
            }
        }
        self.install_authority(authority.into_record());
        Ok(own)
    }

    /// Reads the connected controller and its namespace again and holds them to what the attach accepted for
    /// `entry` under `queue_depth`: the serial, model and PCI identity of the recorded identity; the namespace on
    /// the active list, whose Identify capture equals the attach's; the recorded geometry; the limits the
    /// attach derived, so the reservation share it checked still fits; and the namespace's largest transfer and
    /// its boundary, which the attach kept beside the limits it derived from them. Every read is of SPDK's cache and issues no
    /// device command: the cache changes only where an admin poll served a namespace notice and SPDK's refresh
    /// behind it succeeded, so a change the controller did not notify, or one whose refresh failed, is not seen
    /// here, as it is not seen by the attach under an authority at its confirmation. The driver then submits through the handle of this lookup.
    ///
    /// # Errors
    ///
    /// `Identity` with the part that differs, `Namespace` for a changed capture, changed limits or a changed
    /// largest transfer or boundary; `Geometry`;
    /// `Limits` for namespace facts that admit no limits.
    fn revalidate(&mut self, entry: &NvmeBinding, queue_depth: u32) -> Result<(), SpdkAttachError> {
        use SpdkAttachError::Identity;
        let expected = recorded_identity(entry).map_err(Identity)?;
        let ctrlr = self.ctrlr;
        // SAFETY: the driver's controller stays attached until `detach` consumes the driver and is polled only on
        // this thread,
        // and no native call in this block polls a queue, so its Identify data and its namespace stay live and
        // unwritten for these reads. Walks and lookups of the controller run on this thread alone.
        let (ns, facts) = unsafe {
            let data = N::controller_data(ctrlr.as_ptr());
            let identity = data.as_ref().ok_or(Identity(IdentityPart::Controller))?;
            let device = N::pci_device(ctrlr.as_ptr());
            identity_matches(&identity.sn, &identity.mn, device, &expected).map_err(Identity)?;
            let ns = active_namespace_handle::<N>(ctrlr, expected.nsid)
                .ok_or(Identity(IdentityPart::Namespace))?;
            let raw = IdentifyRaw::capture(identity, N::namespace_data(ns.as_ptr()), expected.nsid);
            if raw.as_ref() != Some(self.facts.identify.raw()) {
                return Err(Identity(IdentityPart::Namespace));
            }
            let mut opts = sys::spdk_nvme_io_qpair_opts::default();
            (
                ns,
                N::namespace_facts(ctrlr.as_ptr(), ns.as_ptr(), &mut opts),
            )
        };
        let capacity = facts.sectors.checked_mul(u64::from(facts.sector_size));
        if facts.sector_size != expected.sector_size || capacity != Some(expected.capacity) {
            return Err(SpdkAttachError::Geometry);
        }
        let limits = facts.limits(queue_depth).map_err(SpdkAttachError::Limits)?;
        let limits = limits.over(queue_depth, self.pairs.len() as u32);
        let kept = self.facts.identify.transfer();
        if limits != self.limits
            || (facts.max_transfer, facts.boundary) != (kept.namespace_max, kept.boundary)
        {
            return Err(Identity(IdentityPart::Namespace));
        }
        self.ns = ns;
        Ok(())
    }
}

/// The claim of a recorded device ahead of every access to it: the host-wide lock of its PCI address, under which
/// the PCI pair the host reads at that address read as the recorded pair. A caller takes the claim ahead of the
/// environment's initialization, which is given the recorded address, and passes it into its attach, so one lock
/// spans the look, the environment's stage and the connect, and a device that took the recorded address is
/// refused before it is touched. The claims of this tree's roads are the bound soak's and the acceptance step's,
/// ahead of their environments, and the claim a caller's stage of the bring-up takes (`CallerStage::claim`). A
/// road that claims nothing ahead of its environment gives the address to the environment with no look ahead of
/// it, and its attach then looks ahead of its connect alone.
///
/// The lock is no pin of the function: a function replaced behind the look is seen by the attach's own look
/// ahead of its connect, which holds the pair once more under the same lock.
pub struct DeviceClaim {
    dir: std::path::PathBuf,
    bdf: String,
    lock: DeviceLock,
    mark: Option<crate::bind::InstanceMark>,
}

impl DeviceClaim {
    #[cfg(test)]
    pub(crate) fn acquire(host: &Host, nvme: &NvmeBinding) -> Result<Self, SpdkAttachError> {
        Self::acquire_marked(host, nvme, None)
    }

    /// `acquire_marked` takes the device lock of `nvme`'s address. Under the lock it requires the live PCI pair to
    /// equal the recorded pair and, when `mark` is `Some`, the host's instance mark at the address to equal `mark`.
    ///
    /// # Errors
    ///
    /// `acquire_marked` maps lock acquisition errors through `SpdkAttachError::of_device_lock`. It returns
    /// `Identity(IdentityPart::Pci)` with the pair the host read, or none, when that pair differs from the recorded
    /// pair. It returns `Identity(IdentityPart::Instance)` when `mark` is `Some` and the host shows another mark or
    /// `None`. Both identity refusals release the lock.
    pub fn acquire_marked(
        host: &Host,
        nvme: &NvmeBinding,
        mark: Option<crate::bind::InstanceMark>,
    ) -> Result<Self, SpdkAttachError> {
        Self::acquire_at(host, &nvme.bdf, |live| live == nvme.pci, mark)
    }

    /// `acquire_at` takes the device lock of `bdf`. Under the lock it requires `recorded` to accept the live PCI pair and, when `mark` is `Some`, the host's instance mark at `bdf` to equal `mark`.
    fn acquire_at(
        host: &Host,
        bdf: &str,
        recorded: impl FnOnce((u16, u16)) -> bool,
        mark: Option<crate::bind::InstanceMark>,
    ) -> Result<Self, SpdkAttachError> {
        let dir = host.under_root(Path::new(DEVICE_LOCKS));
        let lock = DeviceLock::acquire(&dir, bdf).map_err(SpdkAttachError::of_device_lock)?;
        let live = host.pci_id(bdf);
        if !live.is_some_and(recorded) {
            return Err(SpdkAttachError::Identity(IdentityPart::Pci { read: live }));
        }
        if mark.is_some_and(|recorded| host.instance_mark(bdf) != Some(recorded)) {
            return Err(SpdkAttachError::Identity(IdentityPart::Instance));
        }
        Ok(Self {
            dir,
            bdf: bdf.to_owned(),
            lock,
            mark,
        })
    }

    /// `share` returns another claim on the same device lock.
    pub fn share(&self) -> Result<Self, SpdkAttachError> {
        let lock = self.lock.share().map_err(SpdkAttachError::of_device_lock)?;
        Ok(Self {
            dir: self.dir.clone(),
            bdf: self.bdf.clone(),
            lock,
            mark: self.mark,
        })
    }
}

/// The claim of an attach that stands ahead of its tenure's admission: a [`DeviceClaim`] under whose lock the
/// function at the recorded address was also held to the instance the entry's bind bound. Such an attach resets
/// the function before any record of the tenure has passed, and the PCI pair names a controller model alone, so
/// another volume of that model at the address would be reset ahead of the serial's check behind the connect.
/// The withheld attach takes no other claim.
#[cfg(any(test, kestrike_lab))]
pub struct BoundClaim(DeviceClaim);

#[cfg(any(test, kestrike_lab))]
impl BoundClaim {
    /// The claim compares the bind-time `mark` with the instance mark the host reports for `nvme.bdf` while
    /// holding the device lock.
    ///
    /// # Errors
    ///
    /// `Identity(IdentityPart::Unmarked)` for an entry with no mark, ahead of the lock; the refusals of
    /// [`DeviceClaim::acquire_marked`].
    pub fn acquire(
        host: &Host,
        nvme: &NvmeBinding,
        mark: Option<crate::bind::InstanceMark>,
    ) -> Result<Self, SpdkAttachError> {
        let recorded = mark.ok_or(SpdkAttachError::Identity(IdentityPart::Unmarked))?;
        DeviceClaim::acquire_marked(host, nvme, Some(recorded)).map(Self)
    }
}

/// `PortClaim` holds the device lock of the recorded network function until it drops.
#[cfg(any(test, kestrike_lab))]
pub(super) struct PortClaim {
    _lock: DeviceClaim,
}

#[cfg(any(test, kestrike_lab))]
impl PortClaim {
    /// `acquire` takes the device lock of `function`'s address. Under the lock it requires the live PCI pair to be an ENA pair and the host's instance mark at the address to equal `mark`.
    ///
    /// # Errors
    ///
    /// `acquire` returns `Identity(IdentityPart::Unmarked)` before locking if `mark` is `None` and propagates device-lock errors. Under the lock, it returns `Identity(IdentityPart::Pci { read })` if `read` is `None` or contains a pair outside `ENA_PCI`, and `Identity(IdentityPart::Instance)` if the host's instance mark differs from `mark`.
    pub(super) fn acquire(
        host: &Host,
        function: &crate::bind::EniBinding,
        mark: Option<crate::bind::InstanceMark>,
    ) -> Result<Self, SpdkAttachError> {
        let recorded = mark.ok_or(SpdkAttachError::Identity(IdentityPart::Unmarked))?;
        let ena = |live| crate::bind::ENA_PCI.contains(&live);
        let lock = DeviceClaim::acquire_at(host, &function.eni.bdf, ena, Some(recorded))?;
        Ok(Self { _lock: lock })
    }
}

/// The fresh path's admission of an attach, which the standing attach runs ahead of its connect and the install on
/// a withheld attachment runs ahead of its authority: `OwnerLock::prepare_authority` authenticates the assignment,
/// reads the local record the fresh path persisted and confirms the instance through `metadata`. `expected` is the
/// mapped device entry the caller holds, where it holds one, and `limited` whether it holds reservation limits.
/// `rule` governs admission for single-reach entries.
///
/// # Errors
///
/// In this order: `Authority` with the admission's refusal; `Authority(AdmissionError::Binding)` for an admitted
/// entry that differs from `expected`; the refusal of [`served`]; `ReservationLimits` for an unlimited caller over
/// a kind whose ownership mechanism is NVMe reservations.
pub(super) fn fresh_authority(
    host: &Host,
    lock: &OwnerLock,
    metadata: &dyn crate::bind::Metadata,
    expected: Option<&NvmeBinding>,
    limited: bool,
    rule: Rule,
) -> Result<AttachAuthority, SpdkAttachError> {
    let authority = lock
        .prepare_authority(host, metadata)
        .map_err(SpdkAttachError::Authority)?;
    if expected.is_some_and(|expected| expected != authority.mapped()) {
        return Err(SpdkAttachError::Authority(AdmissionError::Binding));
    }
    let mapped = authority.mapped();
    served(mapped, rule)?;
    if !limited && reserves(mapped.kind, mapped.pci) {
        return Err(SpdkAttachError::ReservationLimits);
    }
    Ok(authority)
}

/// The restart's admission of an attach, shared as [`fresh_authority`] is: `OwnerLock::restart_authority` pairs
/// `record`, which the restart checked at its second step, with the device entry of the locked mappings file.
/// `single` is the reach of a single-reach restart's shard record and the entry its sequence built from.
///
/// A file the admission cannot hold to the running host is refused `Stale`, as the connect's own read of the
/// file refuses it (`SpdkDisk::current_entry`), so a restart's caller reads one cause whichever read met the file.
///
/// # Errors
///
/// In this order: `Stale` for a host that shows no instance and boot; `Mappings` for an unreadable mappings file;
/// `Stale` for a file of another instance or boot; `Authority` with the admission's refusal;
/// `Authority(AdmissionError::Binding)` for an admitted entry that differs from `single`'s, then the refusals of
/// [`single_entry`]; with no `single`, the refusal of [`served`].
pub(super) fn restart_authority(
    host: &Host,
    lock: &OwnerLock,
    record: crate::failover::record::LocalRecord,
    single: Option<(crate::storage::device::Reach, &NvmeBinding)>,
) -> Result<AttachAuthority, SpdkAttachError> {
    let authority = lock
        .restart_authority(host, record)
        .map_err(|file| match file {
            MappingsError::Instance | MappingsError::Boot => SpdkAttachError::Stale,
            _ => SpdkAttachError::Mappings,
        })?
        .map_err(|refused| match refused {
            AdmissionError::Instance => SpdkAttachError::Stale,
            refused => SpdkAttachError::Authority(refused),
        })?;
    if let Some((reach, built)) = single {
        if authority.mapped() != built {
            return Err(SpdkAttachError::Authority(AdmissionError::Binding));
        }
        single_entry(built, reach)?;
    } else {
        served(authority.mapped(), Rule::Serving)?;
    }
    Ok(authority)
}

pub(super) fn single_entry(
    mapped: &NvmeBinding,
    reach: crate::storage::device::Reach,
) -> Result<(), SpdkAttachError> {
    let single = reach != crate::storage::device::Reach::Shared
        && crate::bind::identity_reach(mapped.kind, mapped.pci) == reach
        && crate::storage::device::serves_kind(mapped.kind, mapped.pci);
    if !single {
        return Err(SpdkAttachError::Authority(AdmissionError::Binding));
    }
    recorded_namespace(mapped).map_err(SpdkAttachError::Identity)
}

pub(super) fn single_authority(
    host: &Host,
    lock: &OwnerLock,
    metadata: &dyn crate::bind::Metadata,
    (admitted, reach): (AttachAuthority, crate::failover::records::Reach),
    withheld: Option<&NvmeBinding>,
) -> Result<AttachAuthority, SpdkAttachError> {
    let entry = admitted.mapped();
    single_entry(entry, reach)?;
    let current = lock.mappings().map_err(|_| SpdkAttachError::Mappings)?;
    if current.nvme.as_ref() != Some(entry) {
        return Err(SpdkAttachError::Authority(AdmissionError::Binding));
    }
    unattached(entry, withheld)?;
    let reread = lock
        .prepare_authority(host, metadata)
        .map_err(SpdkAttachError::Authority)?;
    if !reread.matches(&admitted) {
        return Err(SpdkAttachError::Authority(AdmissionError::Binding));
    }
    Ok(admitted)
}

pub(super) fn unattached(
    mapped: &NvmeBinding,
    withheld: Option<&NvmeBinding>,
) -> Result<(), SpdkAttachError> {
    match withheld {
        None if address_attached(&mapped.bdf) => Err(SpdkAttachError::AlreadyAttached),
        Some(entry) if entry != mapped => Err(SpdkAttachError::Authority(AdmissionError::Binding)),
        _ => Ok(()),
    }
}

/// The rule [`served`] applies to a single-reach entry.
#[derive(PartialEq, Eq)]
pub(super) enum Rule {
    /// The entry passes [`serves_kind`](crate::storage::device::serves_kind).
    Serving,
    /// The entry passes [`serves_kind`](crate::storage::device::serves_kind) or
    /// [`soaks_kind`](crate::storage::device::soaks_kind).
    Soak,
}

/// # Errors
///
/// `Authority(AdmissionError::Unattached)` for a single-reach `mapped` entry that `rule` refuses.
fn served(mapped: &NvmeBinding, rule: Rule) -> Result<(), SpdkAttachError> {
    let (kind, pci) = (mapped.kind, mapped.pci);
    let shared = crate::bind::identity_reach(kind, pci) == crate::storage::device::Reach::Shared;
    let soaked = rule == Rule::Soak && crate::storage::device::soaks_kind(kind, pci);
    if shared || crate::storage::device::serves_kind(kind, pci) || soaked {
        Ok(())
    } else {
        Err(SpdkAttachError::Authority(AdmissionError::Unattached))
    }
}

#[cfg(test)]
thread_local! {
    /// `attach_restart` runs the test step once after `restart_authority` reads the mappings and before
    /// `connect_locked` rereads them.
    pub(super) static BETWEEN_RESTART_READS: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
}

/// `Checked` identifies which caller-supplied values must match the locked mappings before connection.
#[derive(Clone, Copy)]
enum Checked<'a> {
    /// An attach supplies its authority: the pair it connects under and the mapped device entry that its admission
    /// checked.
    Mapped(&'a AttachAuthority),
    /// An inspection supplies the instance, the boot and the NVMe binding it read.
    Read {
        instance: &'a str,
        boot: &'a str,
        nvme: &'a NvmeBinding,
    },
    #[cfg(any(test, feature = "measure"))]
    Unchecked(Pair),
}

impl Checked<'_> {
    fn own(self) -> Option<Pair> {
        match self {
            Self::Mapped(authority) => Some(authority.pair()),
            Self::Read { .. } => None,
            #[cfg(any(test, feature = "measure"))]
            Self::Unchecked(own) => Some(own),
        }
    }
}

/// What configuring a connected controller produced.
struct Configured {
    ns: NonNull<sys::spdk_nvme_ns>,
    limits: Limits,
    part: u32,
    read_part: u32,
    write_part: u32,
    slice: Slice,
    pairs: Box<[NonNull<sys::spdk_nvme_qpair>]>,
    pci: NonNull<sys::spdk_pci_device>,
    slots: Slots,
    facts: AttachFacts,
    acceptance: DeviceAcceptance,
}

fn off_grain(facts: &AttachFacts, base: u64) -> Option<u64> {
    match PersistenceProfile::derive(facts) {
        Ok(profile) => profile.off_grain(base),
        Err(_) => Some(0),
    }
}

fn parts_of(kind: DeviceKind, boundary: u32, limits: &Limits) -> Option<(u32, u32)> {
    let part =
        AttachShape::part_bytes(kind).filter(|&part| boundary == 0 && part < limits.transfer)?;
    let each = super::super::parts::count(limits.transfer, part);
    let records = super::super::parts::of_table(limits.depth, each, LONG_PARTS)?;
    Some((part, records))
}

struct Parted {
    part: u32,
    read_part: u32,
    write_part: u32,
    records: u32,
    shares: Option<Shares>,
}

fn parted(kind: DeviceKind, boundary: u32, limits: &Limits) -> Parted {
    let whole = Parted {
        part: limits.transfer,
        read_part: limits.transfer,
        write_part: limits.transfer,
        records: limits.depth,
        shares: None,
    };
    let Some((part, records)) = parts_of(kind, boundary, limits) else {
        return whole;
    };
    if records <= limits.commands {
        let read_part = AttachShape::read_part_bytes(kind).unwrap_or(part);
        let write_part = AttachShape::write_part_bytes(kind).unwrap_or(part);
        let each = super::super::parts::count(limits.transfer, read_part.min(write_part));
        return Parted {
            part,
            read_part,
            write_part,
            records: records.max(limits.depth * each).min(limits.commands),
            shares: None,
        };
    }
    match AttachShape::shares(kind, limits.commands) {
        Some(shares) => Parted {
            part,
            read_part: part,
            write_part: part,
            records: limits.commands,
            shares: Some(shares),
        },
        None => whole,
    }
}

fn asked_entries(kind: DeviceKind) -> Option<u32> {
    let row = AttachShape::queue_entries(kind);
    let parts = AttachShape::queue_commands(kind);
    match parts {
        Some(parts) => Some(row.unwrap_or(0).max(super::limits::entries_for(parts))),
        None => row,
    }
}

impl<'l, N: Native> SpdkDisk<'l, N> {
    pub(super) fn hold(&mut self, device: DeviceLock) {
        self.device = Some(device);
    }

    /// Configures the connected controller and returns the running driver
    /// holding a lease from `registration`. On refusal, `configured` stops
    /// the controller ([`disabled_within`](Self::disabled_within)) and detaches
    /// it once `disabled_within` confirms the stop; a detach that returns zero removes its
    /// address from the attached set.
    ///
    /// `registration` counts the controller from entry to `configured`,
    /// before `configure` runs. On success the lease moves into the driver,
    /// and the count ends when the registration accepts the driver's stop
    /// proof. On refusal, a rollback detach that returns zero removes the
    /// address and returns the entry's lease, which restores the previous
    /// count. If the stop stays unproven or the rollback's detach returns a nonzero value, the address
    /// stays marked attached and the lease stays counted permanently. An
    /// unwind out of `configure` or out of the rollback leaves the
    /// lease counted, so the registration refuses to undo while the
    /// controller may still be attached.
    ///
    /// # Safety
    ///
    /// The connection options for `ctrlr` carry `own`'s extended host ID when `own` is `Some` and `kind`'s S3
    /// mechanism is `NvmeReservations`, and a zero host ID in every other case.
    /// The caller invokes this function before allocating a qpair or registering a callback, and only this thread
    /// polls `ctrlr`. The attached set contains `expected.address`, and
    /// no bind or release runs on `expected.address` for `'l`; `attach` borrows
    /// the owner lock for `'l` to guarantee that. Only a successful
    /// confirmation by Get Features shows the controller holds that ID. The
    /// caller must keep `ctrlr` exclusive through the call: active-list
    /// walks, namespace lookups and polls of `ctrlr` run on this thread alone.
    /// When `N`'s admin poll runs SPDK's notice handler, the caller connected
    /// `ctrlr` with `disable_read_changed_ns_list_log_page` set to 1, as
    /// [`confirm_host_id`] requires.
    pub(super) unsafe fn configured(
        ctrlr: NonNull<sys::spdk_nvme_ctrlr>,
        kind: DeviceKind,
        expected: &AcceptedIdentity,
        config: SpdkConfig,
        reservation_limits: Option<ReservationLimits>,
        own: Option<Pair>,
        (registration, deadline): (&mut ArenaRegistration<'_>, Option<&Watchdog>),
    ) -> Result<Self, SpdkAttachError> {
        let lease = registration.device_attached();
        let request = NonNull::from(Box::leak(Box::new(AdminRequest::<16>::new())));
        let mut rings = Vec::new();
        // SAFETY: the caller's contract, and `request` stays allocated until the detach below or until `configure`
        // returns with its command completed.
        let configured = match unsafe {
            Self::configure(
                ctrlr,
                kind,
                expected,
                config,
                reservation_limits,
                sent(kind, expected.pci, own),
                (request, deadline, &mut rings),
            )
        } {
            Ok(configured) => configured,
            Err(error) => {
                let late = "the attach outlived its deadline ahead of its rollback detach";
                super::connect::admit_within(deadline, late);
                let patience = Duration::from_micros(config.timeout_admin_us);
                // SAFETY: after configuration fails, the stop's polls may invoke only the Get Features completion.
                // `request` stays allocated through the polls.
                let kept = if unsafe { Self::disabled_within(ctrlr, patience, deadline) } {
                    super::connect::admit_within(deadline, late);
                    // SAFETY: `disabled_within` confirmed that the controller is disabled. The detach may invoke only
                    // the Get Features completion, and `request` stays allocated through the detach.
                    (unsafe { N::detach(ctrlr.as_ptr()) } != 0).then_some(Kept::Undetached)
                } else {
                    Some(Kept::Unproven)
                };
                match kept {
                    None => {
                        release(&expected.address);
                        if let Err(error) = registration.device_stopped(lease.stopped()) {
                            unreachable!(
                                "the entry's lease names the registration it was taken from: {error:?}"
                            );
                        }
                        // SAFETY: the detach ended every admin command, so SPDK holds no pointer to the request.
                        drop(unsafe { Box::from_raw(request.as_ptr()) });
                        for ring in rings.drain(..) {
                            // SAFETY: `ring` is a live allocation of `N::completion_ring`, and the detach succeeded.
                            unsafe { N::free_completion_ring(ring) };
                        }
                        #[cfg(test)]
                        ROLLBACK_FREED.set(ROLLBACK_FREED.get() + 1);
                    }
                    // The controller may still be attached, so `request` stays allocated. Only an accepted stop proof
                    // ends the count, and `device_kept` drops the lease, so `registration` keeps the entry's lease
                    // counted permanently and refuses undo.
                    Some(why) => registration.device_kept(lease, why),
                }
                return Err(error);
            }
        };
        // SAFETY: On success, `configure` has completed any Get Features command it submitted with `request`.
        drop(unsafe { Box::from_raw(request.as_ptr()) });
        let ready = registration.readiness();
        // SAFETY: `ctrlr` is the attached controller, which stays valid until this driver detaches it.
        let segments = unsafe { N::pointers(ctrlr.as_ptr()) }.segments();
        Ok(Self {
            authority: None,
            ctrlr,
            ns: configured.ns,
            pairs: configured.pairs,
            ring_memory: rings,
            reaps: completion_cap(configured.limits.io_queue_size),
            turn: 0,
            lane: None,
            segments,
            pci: configured.pci,
            picks_to_removal_read: PICKS_BEFORE_REMOVAL_READ,
            slots: Some(configured.slots),
            limits: configured.limits,
            part: configured.part,
            read_part: configured.read_part,
            write_part: configured.write_part,
            slice: configured.slice,
            reservation_limits: reservation_limits.filter(|_| reserves(kind, expected.pci)),
            own,
            state: State::Running,
            loss: LossLatch::default(),
            drained: false,
            registered: None,
            medium_withheld: false,
            reservation_registered: None,
            registration: lease.registration(),
            ready,
            lease: Some(lease),
            address: expected.address.clone(),
            nsid: expected.nsid,
            statistics: Arc::default(),
            log_page: LogPage::None,
            notes: DeviceNotes::default(),
            host_id: None,
            stop: None,
            event: None,
            device: None,
            facts: configured.facts,
            acceptance: configured.acceptance,
            #[cfg(test)]
            stall: None,
            holder: Sole,
            _lock: PhantomData,
            _owner_thread: PhantomData,
            _native: PhantomData,
        })
    }
}

impl<N: Native, H: Holder> SpdkDisk<'_, N, H> {
    /// Starts the controller disable. [`disable_step`](Self::disable_step) reads CC.EN and CSTS.RDY to decide
    /// whether the disable completed.
    ///
    /// # Safety
    ///
    /// `ctrlr` is attached and polled only on this thread, and every callback argument SPDK holds for it stays
    /// allocated until the detach.
    unsafe fn start_disable(ctrlr: NonNull<sys::spdk_nvme_ctrlr>) -> QuiesceStatus {
        // SAFETY: the caller keeps `ctrlr` attached, confines polling to this thread, and keeps callback
        // arguments allocated through the detach.
        disconnect_outcome(unsafe { N::disconnect(ctrlr.as_ptr()) })
    }

    /// Polls the admin queue, which advances a started disable, and reads CC and CSTS.
    ///
    /// # Safety
    ///
    /// As [`start_disable`](Self::start_disable).
    unsafe fn disable_step(ctrlr: NonNull<sys::spdk_nvme_ctrlr>) -> StopReport {
        // SAFETY: the caller keeps `ctrlr` attached and polled only on this thread, with the callback arguments
        // the poll may write allocated; the masks come from the native layout.
        unsafe {
            N::process_admin_completions(ctrlr.as_ptr());
            let (cc, csts) = N::registers(ctrlr.as_ptr());
            let proven = disable_proven(
                cc,
                csts,
                sys::spdk_sys_nvme_cc_en_mask(),
                sys::spdk_sys_nvme_csts_rdy_mask(),
            );
            StopReport { cc, csts, proven }
        }
    }

    /// After configuration fails, `disabled_within` runs the disconnect and polling steps of
    /// [`quiesce`](Disk::quiesce) until a register read proves the disable, `patience` passes or `deadline` is
    /// due, and returns whether a read proved it.
    ///
    /// # Safety
    ///
    /// As [`start_disable`](Self::start_disable).
    unsafe fn disabled_within(
        ctrlr: NonNull<sys::spdk_nvme_ctrlr>,
        patience: Duration,
        deadline: Option<&Watchdog>,
    ) -> bool {
        let stopping = Instant::now();
        // SAFETY: the caller keeps `ctrlr` attached, confines polling to this thread, and keeps callback
        // arguments allocated through the detach.
        let _ = unsafe { Self::start_disable(ctrlr) };
        loop {
            if deadline.is_some_and(Watchdog::due) {
                return false;
            }
            // SAFETY: the caller keeps `ctrlr` attached, confines polling to this thread, and keeps every
            // callback argument SPDK holds for `ctrlr` allocated through the detach.
            if unsafe { Self::disable_step(ctrlr) }.proven {
                return true;
            }
            if stopping.elapsed() > patience {
                return false;
            }
        }
    }

    /// `IdentifyRaw::capture` copies controller data from the same Identify structure that `identity_matches`
    /// reads, and the acceptance record uses that copy. A record that holds [`SupplyRefusal::NoMechanism`](super::super::SupplyRefusal::NoMechanism) ends the
    /// configuration. After the confirmation succeeds, [`namespace_unchanged`] reads the namespace again from SPDK's
    /// cache. The driver submits I/O through the namespace handle from the second lookup, and allocates the qpair on
    /// `ctrlr` using the second read's default qpair options and the first read's limits; the two reads' facts are
    /// equal.
    ///
    /// When `exhid` is `None`, the driver submits I/O through the first lookup's handle and allocates the qpair with
    /// the first read's default qpair options and limits.
    ///
    /// # Safety
    ///
    /// When `exhid` is `Some`, the connection options for `ctrlr` carry that
    /// extended host ID. `ctrlr` has no qpair allocated and no callback registered, and is
    /// polled only on this thread. `request` meets the contract of
    /// [`confirm_host_id`], whose success alone shows the controller holds
    /// `exhid`. The caller must keep `ctrlr` exclusive through the call:
    /// active-list walks, namespace lookups and polls of `ctrlr` run on this
    /// thread alone. When `N`'s admin poll runs SPDK's notice handler, the
    /// caller connected `ctrlr` with `disable_read_changed_ns_list_log_page`
    /// set to 1, as [`confirm_host_id`] requires.
    unsafe fn configure(
        ctrlr: NonNull<sys::spdk_nvme_ctrlr>,
        kind: DeviceKind,
        expected: &AcceptedIdentity,
        config: SpdkConfig,
        reservation_limits: Option<ReservationLimits>,
        exhid: Option<Exhid>,
        (request, deadline, rings): (
            NonNull<AdminRequest<16>>,
            Option<&Watchdog>,
            &mut Vec<NonNull<sys::spdk_nvme_cpl>>,
        ),
    ) -> Result<Configured, SpdkAttachError> {
        use SpdkAttachError::Identity;
        // SAFETY: the controller's identity data and namespace live as long as it stays attached, and no admin completion runs in this block, so nothing writes either structure during the copy.
        // The caller must keep the controller exclusive from `N::first_active_namespace` through `N::namespace`: the walk reads the namespace tree, and `N::namespace` can insert a node for an in-range ID.
        let (ns, raw, pci) = unsafe {
            let data = N::controller_data(ctrlr.as_ptr());
            let identity = data.as_ref().ok_or(Identity(IdentityPart::Controller))?;
            let device = N::pci_device(ctrlr.as_ptr());
            let ns = active_namespace_handle::<N>(ctrlr, expected.nsid)
                .ok_or(Identity(IdentityPart::Namespace))?;
            let pci =
                identity_matches(&identity.sn, &identity.mn, device, expected).map_err(Identity)?;
            let raw = IdentifyRaw::capture(identity, N::namespace_data(ns.as_ptr()), expected.nsid);
            (ns, raw, pci)
        };
        let raw = raw.ok_or(SpdkAttachError::Capture)?;
        let reserves = reserves(kind, expected.pci);
        if reserves && raw.ctratt() & 1 == 0 {
            return Err(SpdkAttachError::ExtendedReportUnsupported);
        }
        let mut defaults = sys::spdk_nvme_io_qpair_opts::default();
        // SAFETY: The active-list walk found `expected.nsid` on `ctrlr`, and `ns` points to that namespace. Only this thread polls `ctrlr`.
        let facts = unsafe { N::namespace_facts(ctrlr.as_ptr(), ns.as_ptr(), &mut defaults) };
        let limits = facts
            .limits(config.queue_depth)
            .map_err(SpdkAttachError::Limits)?;
        let share_fits = reservation_limits.is_some_and(|reservations| {
            reservations.commands() < limits.depth && reservations.report_bytes() <= limits.transfer
        });
        if reserves && !share_fits {
            return Err(SpdkAttachError::ReservationLimits);
        }
        let capacity = facts.sectors.checked_mul(u64::from(facts.sector_size));
        if facts.sector_size != expected.sector_size || capacity != Some(expected.capacity) {
            return Err(SpdkAttachError::Geometry);
        }
        let identify = IdentifySnapshot::new(
            raw,
            TransferLimits {
                namespace_max: facts.max_transfer,
                boundary: facts.boundary,
                command: limits.transfer,
            },
        );
        let attach_facts = AttachFacts {
            identity: AttachedIdentity {
                serial: expected.serial.clone(),
                nsid: expected.nsid,
                sector_size: expected.sector_size,
                capacity: expected.capacity,
            },
            identify,
            kind,
            block_write: BlockWrite::Atomic,
            read_share: ReadShare::Kept,
        };
        let (mut attach_facts, acceptance) = DeviceAcceptance::form_over(
            kind,
            expected.address.clone(),
            expected.model.clone(),
            expected.pci,
            attach_facts,
            share_fits,
        );
        if acceptance.unsupplied() {
            return Err(SpdkAttachError::Unsupplied(Box::new(acceptance)));
        }
        let slice = match config.slice {
            Some(slice) => slice
                .on(limits.capacity, |base| off_grain(&attach_facts, base))
                .map_err(SpdkAttachError::Limits)?,
            None => Slice::whole(limits.capacity),
        };
        let (ns, mut qopts) = match exhid {
            Some(exhid) => {
                // SAFETY: the caller's contract; with no qpair or timeout callback registered, `admin_done`, which writes only
                // `request`, is the only application callback its admin polls run, and it leaves the controller connected.
                // `namespace_unchanged` reads SPDK's cache after the confirmation polls process pending notices.
                unsafe {
                    confirm_host_id::<N>(
                        ctrlr,
                        exhid,
                        request,
                        Duration::from_micros(config.timeout_admin_us),
                    )
                }?;
                // SAFETY: `configure`'s contract keeps `ctrlr` exclusive to this thread, and `confirm_host_id` returned `Ok`
                // after admin polls that each succeeded, so the controller is still connected.
                unsafe {
                    namespace_unchanged::<N>(
                        ctrlr,
                        expected.nsid,
                        attach_facts.identify.raw(),
                        facts,
                    )
                }?
            }
            None => (ns, defaults),
        };
        qopts.io_queue_size = limits.io_queue_size;
        let most = limits.over(config.queue_depth, config.queue_pairs);
        let most = parts_of(kind, facts.boundary, &most).map_or(0, |(_, records)| records);
        let requests = qopts.io_queue_requests.max(limits.io_queue_requests);
        qopts.io_queue_requests = requests.max(most);
        // A submit writes its queue entry; the next ordinary completion poll rings the
        // submission doorbell once for all entries written since the last ring.
        qopts.__bindgen_anon_1.delay_cmd_submit = true;
        let entries = limits.io_queue_size;
        let mut pairs = Vec::new();
        while (pairs.len() as u64) < u64::from(config.queue_pairs) {
            super::connect::admit_within(
                deadline,
                "the attach outlived its deadline ahead of its queue pair",
            );
            // SAFETY: the controller is connected.
            let ring = unsafe { N::completion_ring(ctrlr.as_ptr(), entries) };
            let Some(ring) = NonNull::new(ring) else {
                break;
            };
            rings.push(ring);
            qopts.cq.vaddr = ring.as_ptr();
            qopts.cq.buffer_size = ring_bytes(entries) as u64;
            // SAFETY: the controller is connected and `qopts` holds its defaults with the sizes above.
            let pair = unsafe { N::alloc_io_qpair(ctrlr.as_ptr(), &qopts) };
            let Some(pair) = NonNull::new(pair) else {
                break;
            };
            pairs.push(pair);
        }
        if pairs.is_empty() {
            return Err(SpdkAttachError::Qpair(Box::new(acceptance)));
        }
        let taken = pairs.len() as u32;
        let limits = limits.over(config.queue_depth, taken);
        let Parted {
            part,
            read_part,
            write_part,
            records,
            shares,
        } = parted(kind, facts.boundary, &limits);
        attach_facts.identify.share(shares);
        attach_facts.identify.grant(QueueGrant {
            entries: limits.io_queue_size,
            commands: limits.commands,
            pairs: taken,
            part,
        });
        let placed = rings.iter().take(pairs.len());
        let placed: Vec<Ring> = placed
            .map(|ring| Ring::new(ring.as_ptr(), entries))
            .collect();
        let slots = Slots::over(records, &placed, limits.commands);
        #[cfg(test)]
        super::disk_tests::scripted_sector(
            [0, records - 1].map(|index| slots.context(index).addr()),
            limits.sector_size,
        );
        super::connect::admit_within(
            deadline,
            "the attach outlived its deadline ahead of its timeout registration",
        );
        if let Some(io_us) = config.timeout_io_us {
            // SAFETY: the timeout argument stays allocated until detach, after which SPDK holds no pointer to it.
            unsafe {
                N::register_timeout(
                    ctrlr.as_ptr(),
                    io_us,
                    config.timeout_admin_us,
                    Some(staging::timed_out),
                    slots.timeout_arg(),
                );
            }
        }
        Ok(Configured {
            ns,
            limits,
            part,
            read_part,
            write_part,
            slice,
            pairs: pairs.into_boxed_slice(),
            pci,
            slots,
            facts: attach_facts,
            acceptance,
        })
    }
}

impl<N: Native> SpdkDisk<'_, N> {
    /// A handle through which any thread asks this driver for the EBS statistics page and reads the latest reading.
    /// The owner thread's [`Disk::service`] calls submit the log-page command and poll the admin queue for it.
    pub fn statistics(&self) -> StatisticsHandle {
        StatisticsHandle(Arc::clone(&self.statistics))
    }
}

#[cfg(test)]
impl SpdkDisk<'_> {
    /// Makes the next `count` commands of opcode `opc` on this driver's qpair
    /// complete with status `(sct, sc)`: with `do_not_submit`, SPDK holds each
    /// one off the device for `timeout_us` and synthesizes its completion;
    /// without it, the device runs the command and SPDK rewrites its status.
    /// Returns SPDK's result.
    pub(crate) fn inject(
        &mut self,
        opc: u8,
        do_not_submit: bool,
        timeout_us: u64,
        count: u32,
        (sct, sc): (u8, u8),
    ) -> i32 {
        assert_eq!(
            self.state,
            State::Running,
            "injection needs a running driver"
        );
        // SAFETY: a running native driver's controller and qpair are live SPDK objects, polled only on this thread.
        unsafe {
            sys::spdk_nvme_qpair_add_cmd_error_injection(
                self.ctrlr.as_ptr(),
                self.pairs[0].as_ptr(),
                opc,
                do_not_submit,
                timeout_us,
                count,
                sct,
                sc,
            )
        }
    }

    /// Removes the injection [`inject`](Self::inject) installed for `opc`.
    pub(crate) fn clear_injection(&mut self, opc: u8) {
        assert_eq!(
            self.state,
            State::Running,
            "injection needs a running driver"
        );
        // SAFETY: as for `inject`.
        unsafe {
            sys::spdk_nvme_qpair_remove_cmd_error_injection(
                self.ctrlr.as_ptr(),
                self.pairs[0].as_ptr(),
                opc,
            );
        }
    }
}

#[cfg(test)]
impl SpdkDisk<'_, super::disk_tests::Scripted> {
    /// The constructor returns a running driver backed by the scripted fixture. The fixture treats the driver's
    /// `SCRIPTED_*` controller, namespace, qpair and PCI device pointers as opaque handles.
    pub(crate) fn scripted(address: &str, limits: Limits) -> Self {
        Self::scripted_with(address, (limits, 1), None, Readiness::verified())
    }

    pub(crate) fn scripted_pairs(address: &str, limits: Limits, pairs: u32) -> Self {
        Self::scripted_with(address, (limits, pairs), None, Readiness::verified())
    }

    /// `scripted_hdd` returns a scripted driver over `pairs` qpairs whose attach facts state the kind `hdd` and
    /// an optimal I/O boundary of `boundary` sectors.
    pub(crate) fn scripted_hdd(address: &str, limits: Limits, pairs: u32, boundary: u32) -> Self {
        let mut disk = Self::scripted_pairs(address, limits, pairs);
        let kept = disk.facts.identify.transfer();
        disk.facts.identify = IdentifySnapshot::new(
            IdentifyRaw::from_parts(1, Box::new([0; IDENTIFY_LEN]), Box::new([0; IDENTIFY_LEN])),
            TransferLimits { boundary, ..kept },
        );
        disk.facts.kind = DeviceKind::Hdd;
        let Parted {
            part,
            read_part,
            write_part,
            records,
            shares,
        } = parted(DeviceKind::Hdd, boundary, &limits);
        disk.facts.identify.share(shares);
        if records != limits.depth {
            let rings = disk.staging().rings();
            let slots = Slots::over(records, &rings, limits.commands);
            let contexts = [0, records - 1].map(|index| slots.context(index).addr());
            super::disk_tests::scripted_sector(contexts, limits.sector_size);
            if let Some(first) = disk.slots.replace(slots) {
                // SAFETY: The driver retains exclusive access to its initial slots before its first native call.
                unsafe { first.free() };
            }
        }
        (disk.part, disk.read_part, disk.write_part) = (part, read_part, write_part);
        disk
    }

    /// A scripted driver holding a lease from `registration`.
    pub(crate) fn scripted_leased(
        address: &str,
        limits: Limits,
        registration: &mut ArenaRegistration<'_>,
    ) -> Self {
        Self::scripted_with(
            address,
            (limits, 1),
            Some(registration.device_attached()),
            registration.readiness(),
        )
    }

    fn scripted_with(
        address: &str,
        (limits, pairs): (Limits, u32),
        lease: Option<DeviceLease>,
        ready: Readiness,
    ) -> Self {
        super::attach_tests::hold_address(address);
        let rings = super::disk_tests::scripted_rings(pairs, limits.io_queue_size);
        let placed = rings.iter();
        let placed: Vec<Ring> = placed
            .map(|ring| Ring::new(ring.as_ptr(), limits.io_queue_size))
            .collect();
        let slots = Slots::over(limits.depth, &placed, limits.commands);
        let contexts = [0, limits.depth - 1].map(|index| slots.context(index).addr());
        super::disk_tests::scripted_sector(contexts, limits.sector_size);
        let facts = AttachFacts {
            identity: AttachedIdentity {
                serial: "vol0".to_owned(),
                nsid: 1,
                sector_size: limits.sector_size,
                capacity: limits.capacity,
            },
            identify: IdentifySnapshot::new(
                IdentifyRaw::from_parts(
                    1,
                    Box::new([0; IDENTIFY_LEN]),
                    Box::new([0; IDENTIFY_LEN]),
                ),
                TransferLimits {
                    namespace_max: limits.transfer,
                    boundary: 0,
                    command: limits.transfer,
                },
            ),
            kind: crate::bind::DeviceKind::Ebs,
            block_write: BlockWrite::Atomic,
            read_share: ReadShare::Kept,
        };
        let (facts, acceptance) = DeviceAcceptance::form_over(
            crate::bind::DeviceKind::Ebs,
            address.to_owned(),
            String::new(),
            (0, 0),
            facts,
            true,
        );
        Self {
            authority: None,
            ctrlr: NonNull::new(std::ptr::without_provenance_mut(SCRIPTED_CTRLR)).unwrap(),
            ns: NonNull::new(std::ptr::without_provenance_mut(SCRIPTED_NS)).unwrap(),
            pairs: (0..pairs as usize)
                .map(|pair| std::ptr::without_provenance_mut(SCRIPTED_QPAIR + pair))
                .map(|handle| NonNull::new(handle).unwrap())
                .collect(),
            ring_memory: rings,
            reaps: completion_cap(limits.io_queue_size),
            turn: 0,
            lane: None,
            segments: super::disk_tests::SCRIPT
                .with_borrow(super::disk_tests::Script::pointers)
                .segments(),
            pci: NonNull::new(std::ptr::without_provenance_mut(SCRIPTED_DEVICE)).unwrap(),
            picks_to_removal_read: PICKS_BEFORE_REMOVAL_READ,
            slots: Some(slots),
            limits,
            part: limits.transfer,
            read_part: limits.transfer,
            write_part: limits.transfer,
            slice: Slice::whole(limits.capacity),
            reservation_limits: None,
            own: Some(Pair {
                exhid: Exhid::new([1; 16]).unwrap(),
                key: crate::failover::identity::Key::decode((1 << 32) | 1).unwrap(),
            }),
            state: State::Running,
            loss: LossLatch::default(),
            drained: false,
            registered: None,
            medium_withheld: false,
            reservation_registered: None,
            registration: lease
                .as_ref()
                .map_or(RegistrationId::SCRIPTED, DeviceLease::registration),
            ready,
            lease,
            address: address.to_owned(),
            nsid: 1,
            statistics: Arc::default(),
            log_page: LogPage::None,
            notes: DeviceNotes::default(),
            host_id: None,
            stop: None,
            event: None,
            device: None,
            facts,
            acceptance,
            stall: None,
            holder: Sole,
            _lock: PhantomData,
            _owner_thread: PhantomData,
            _native: PhantomData,
        }
    }

    /// Tests treat the range from `memory`'s backing base up to `usize::MAX` (exclusive) as registered for both
    /// commands and reservations.
    pub(crate) fn mark_verified(&mut self, memory: DmaRange) {
        let base = memory.addr().as_ptr().addr() - memory.offset();
        self.registered = Some((base, usize::MAX - base));
        self.reservation_registered = self.registered;
    }
}

impl<N: Native, H: Holder> SpdkDisk<'_, N, H> {
    pub(super) fn staging(&mut self) -> &mut Staging {
        let Some(slots) = &mut self.slots else {
            unreachable!("slots live until the driver detaches")
        };
        // SAFETY: no native call is in progress, so no callback reaches the
        // cell, and `&mut self` keeps this the only reference into it.
        unsafe { slots.staging() }
    }

    /// Installs fixture bounds for a scripted queue.
    #[cfg(test)]
    pub(crate) fn set_reservation_limits(&mut self, limits: ReservationLimits) {
        self.reservation_limits = Some(limits);
    }

    /// Reports a command timeout for `cid` to the driver's timeout callback, as SPDK does once a command passes the I/O threshold.
    #[cfg(test)]
    pub(crate) fn report_timeout(&mut self, cid: u16) {
        let arg = self.slots.as_ref().map(Slots::timeout_arg);
        // SAFETY: the slots stay allocated while the driver lives, and no native call is in progress.
        unsafe {
            staging::timed_out(
                arg.expect("slots live until detach"),
                self.ctrlr.as_ptr(),
                self.pairs[0].as_ptr(),
                cid,
            );
        }
    }

    /// Makes the next quiesce that would read the registers run `stall` first.
    #[cfg(test)]
    pub(crate) fn stall_before_proof(&mut self, stall: impl FnOnce() + 'static) {
        self.stall = Some(Box::new(stall));
    }

    /// Lets one test submit past the namespace's end, so the device itself refuses the range.
    #[cfg(test)]
    pub(crate) fn widen_capacity(&mut self, bytes: u64) {
        self.limits.capacity += bytes;
        self.slice.length += bytes;
    }

    /// `serve` applies the same slice checks as attach.
    #[cfg(test)]
    pub(crate) fn serve(&mut self, slice: Slice) -> Result<(), LimitsError> {
        self.slice = slice.on(self.limits.capacity, |base| off_grain(&self.facts, base))?;
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn set_facts(&mut self, facts: AttachFacts) {
        self.set_facts_as(self.acceptance.kind(), facts);
    }

    #[cfg(test)]
    pub(crate) fn set_facts_as(&mut self, kind: DeviceKind, facts: AttachFacts) {
        let share_fits = match self.acceptance.ownership().reading() {
            super::super::Observation::Read(reading) => reading.share_fits,
            super::super::Observation::Undecodable(_) => true,
        };
        let held = self.acceptance.identity();
        (self.facts, self.acceptance) = DeviceAcceptance::form_over(
            kind,
            held.address.clone(),
            held.model.clone(),
            held.pci,
            facts,
            share_fits,
        );
    }

    /// Takes `record` as this attach's and closes the medium gate until a gate pass for the own pair.
    fn install_authority(&mut self, record: crate::failover::record::LocalRecord) {
        self.own = Some(record.pair());
        self.authority = Some(record);
        self.medium_withheld = true;
    }

    /// The pair the driver connected or was installed under.
    ///
    /// # Panics
    ///
    /// On a driver that holds no pair: an inspection's, and a withheld attachment's before its install, which
    /// is also what a refused install and the stop of an unused connect hand back. A caller that holds such a
    /// driver reads [`pair`](Self::pair).
    pub fn own(&self) -> Pair {
        self.own
            .expect("a driver outside an inspection and a withheld attachment holds its pair")
    }

    /// The pair the driver connected or was installed under, and `None` for a driver that holds none: an
    /// inspection's, and a withheld attachment's before its install.
    pub fn pair(&self) -> Option<Pair> {
        self.own
    }

    /// This driver with no pair, as a withheld attachment holds none before its install.
    #[cfg(test)]
    pub(crate) fn without_pair(mut self) -> Self {
        self.own = None;
        self
    }

    #[cfg(test)]
    pub(crate) fn set_authority(&mut self, authority: AttachAuthority) {
        self.install_authority(authority.into_record());
    }

    #[cfg(test)]
    pub(crate) fn set_acceptance(&mut self, acceptance: DeviceAcceptance) {
        self.acceptance = acceptance;
    }

    #[cfg(test)]
    pub(crate) fn take_device_lock(&mut self) -> Option<DeviceLock> {
        self.device.take()
    }

    #[cfg(test)]
    pub(crate) fn set_own(&mut self, own: Pair) {
        self.own = Some(own);
    }

    /// Returns the attachment pair persisted before connect.
    #[cfg(test)]
    pub(crate) fn authority_pair(&self) -> Option<Pair> {
        self.authority
            .as_ref()
            .map(crate::failover::record::LocalRecord::pair)
    }

    /// The data range and the reservation gate's range, as the two gates hold them in that order, and whether
    /// the driver holds a pair.
    #[cfg(test)]
    pub(crate) fn gates(&self) -> ([Option<(usize, usize)>; 2], bool) {
        (
            [self.registered, self.reservation_registered],
            self.own.is_some(),
        )
    }

    /// Advances the statistics request of a running driver: while the log-page command is outstanding, polls the admin queue once and publishes the reading once the command's callback ran; otherwise submits the command when a handle asked for one.
    /// A terminal staged during the admin poll, a failed poll or a failed controller turns the driver gone, and so does a namespace that SPDK's cache no longer holds as the attach accepted it behind the poll ([`namespace_accepted`](Self::namespace_accepted)): the poll can serve a namespace notice.
    /// A submit SPDK accepts while the driver leaves `State::Running` abandons the log-page request and answers `DeviceGone`.
    /// Behind each statistics page the driver reads the Changed Namespace List by a request of its own ([`read_changed_list`](Self::read_changed_list)), which the same polls advance; a request a handle makes meanwhile waits for that read.
    /// A driver that left `State::Running` answers `DeviceGone` for its outstanding command and its pending requests ([`abandon_statistics`](Self::abandon_statistics)).
    /// A stopped driver's call finds neither: the quiesce that proved the stop abandoned the command, and behind `Shared::stop` a request sets no flag and publishes its own `DeviceGone`, so the call consumes no request and publishes nothing.
    fn serve_statistics(&mut self) {
        if self.state != State::Running {
            self.abandon_statistics();
            return;
        }
        if let LogPage::Outstanding(request, _) | LogPage::Listing(request) = self.log_page {
            let ctrlr = self.ctrlr.as_ptr();
            // SAFETY: the controller is attached and polled only on this thread; admin-poll callbacks reach the log-page request, a kept Host Identifier request and the staging cell, and the driver holds no reference into any of them.
            let rc = self.outside_poll(|| unsafe { N::process_admin_completions(ctrlr) });
            if rc < 0 {
                self.failed(ControllerEvent::Reset, Some(-rc));
            }
            if self.state == State::Running && !self.namespace_accepted() {
                self.failed(ControllerEvent::Reset, None);
            }
            if self.state != State::Running {
                self.abandon_statistics();
                return;
            }
            self.take_log_page(request);
        } else if let Some(answered) = self.statistics.take_request() {
            if self.notes.instance_store {
                self.statistics.publish(answered, Err(INSTANCE_STORE_PAGE));
                self.read_changed_list();
                return;
            }
            let request = NonNull::from(Box::leak(Box::new(AdminRequest::<PAGE_LEN>::new())));
            // SAFETY: the request was just allocated and stays live.
            let (payload, len, callback, arg) = unsafe { AdminRequest::command(request) };
            let (ctrlr, nsid) = (self.ctrlr.as_ptr(), self.nsid);
            // SAFETY: the controller is attached; the page and the callback argument live in the request, which stays allocated until its callback ran; callbacks the submit runs reach the request and the staging cell, and the driver holds no reference into either.
            let rc = self.outside_poll(|| unsafe {
                N::get_log_page(ctrlr, LOG_PAGE, nsid, payload, len, callback, arg)
            });
            if rc == 0 {
                self.log_page = LogPage::Outstanding(request, answered);
                if self.state != State::Running {
                    self.abandon_statistics();
                } else {
                    self.take_log_page(request);
                }
                return;
            }
            // SAFETY: SPDK refused the command, so it holds no reference to the request.
            drop(unsafe { Box::from_raw(request.as_ptr()) });
            let (_, gone) = refusal_for(rc);
            if gone {
                self.failed(ControllerEvent::Reset, Some(-rc));
            }
            // `take_request` consumed the request flag, so this branch answers the request itself, with the
            // consumption's receipt.
            let failure = if self.state == State::Running {
                StatisticsFailure::Refused(rc)
            } else {
                self.gone_failure()
            };
            self.statistics.publish(answered, Err(failure));
        }
    }

    /// Publishes the outstanding log-page command's outcome once its callback ran, inside the submit or a later admin
    /// poll. `request` is the request `log_page` names as outstanding. Behind a published statistics page it
    /// submits the driver's read of the Changed Namespace List, and for that read it takes the list's verdict in
    /// the page's place. The page's outcome is published with the receipt its consumption returned, which ends
    /// the requests it answers; the list read answers no request, publishes nothing and ends none, and the
    /// handles read it as outstanding from its submit until this call took its outcome
    /// ([`StatisticsHandle::listing`]).
    fn take_log_page(&mut self, request: NonNull<AdminRequest<PAGE_LEN>>) {
        // SAFETY: the request stays allocated while `log_page` names it, and its callback runs only on this thread.
        let Some(status) = (unsafe { (*request.as_ptr()).status }) else {
            return;
        };
        let answered = match self.log_page {
            LogPage::Outstanding(_, answered) => Some(answered),
            _ => None,
        };
        self.log_page = LogPage::None;
        // SAFETY: The callback has completed, and the driver exclusively owns the request allocated with `Box`.
        let request = unsafe { Box::from_raw(request.as_ptr()) };
        let completed = DeviceStatus::Nvme(status);
        if let Some(event) = ControllerEvent::of_status(completed) {
            self.failed(event, None);
        }
        let read = matches!(completed.classify(PAGE_LEN as u32), Classification::Success);
        let Some(answered) = answered else {
            self.statistics.list(false);
            let names_own = read && !list_spares(&request.payload, self.nsid);
            if names_own && self.notes.grown.is_none() {
                self.failed(ControllerEvent::Reset, None);
            }
            if completed.refuses_log_page() {
                self.notes.list_refused = Some(status);
                self.statistics.note(self.notes);
            }
            return;
        };
        let outcome = if read {
            parse(&request.payload).map_err(StatisticsFailure::Parse)
        } else {
            Err(StatisticsFailure::Status(status))
        };
        if outcome == Err(INSTANCE_STORE_PAGE) {
            self.notes.instance_store = true;
            self.statistics.note(self.notes);
        }
        self.statistics.publish(answered, outcome);
        self.read_changed_list();
    }

    /// Reads the Changed Namespace List (log page 04h) by a request of the driver's own, behind a statistics
    /// page whose polls may have served a Namespace Attribute Changed notice. SPDK's handler leaves the list
    /// unread under the option every connect sets, so the notice stays uncleared and the controller reports no
    /// further one on the connection; this read, which leaves the Retain Asynchronous Event bit clear, clears
    /// it, and a later change of a namespace raises its notice again.
    ///
    /// An empty list, or one that names other namespaces alone, leaves the driver serving. A list that names the
    /// driver's namespace or every namespace ends the use of the connection while `notes.grown` is `None`: SPDK refreshes its cache only inside its notice handler, ahead of this read, and
    /// the driver holds no Identify command to refresh behind it, so a change between that refresh and this read
    /// would stay hidden from every later compare while commands were still sized from the accepted geometry.
    /// The driver turns gone and submits nothing more.
    fn read_changed_list(&mut self) {
        /// The Changed Namespace List's log page identifier, and the namespace ID of a log page that belongs to
        /// the controller (NVMe base specification 2.0c, section 5.16.1.5).
        const CHANGED_NAMESPACES: (u8, u32) = (0x04, u32::MAX);
        if self.state != State::Running || self.notes.list_refused.is_some() {
            return;
        }
        let request = NonNull::from(Box::leak(Box::new(AdminRequest::<PAGE_LEN>::new())));
        // SAFETY: the request was just allocated and stays live.
        let (payload, len, callback, arg) = unsafe { AdminRequest::command(request) };
        let ctrlr = self.ctrlr.as_ptr();
        let (page, nsid) = CHANGED_NAMESPACES;
        // SAFETY: the controller is attached; the page and the callback argument live in the request, which stays allocated until its callback ran; callbacks the submit runs reach the request and the staging cell, and the driver holds no reference into either.
        let rc = self.outside_poll(|| unsafe {
            N::get_log_page(ctrlr, page, nsid, payload, len, callback, arg)
        });
        if rc != 0 {
            // SAFETY: SPDK refused the command, so it holds no reference to the request.
            drop(unsafe { Box::from_raw(request.as_ptr()) });
            if refusal_for(rc).1 {
                self.failed(ControllerEvent::Reset, Some(-rc));
            }
            return;
        }
        self.log_page = LogPage::Listing(request);
        self.statistics.list(true);
        if self.state == State::Running {
            self.take_log_page(request);
        }
    }

    fn gone_failure(&self) -> StatisticsFailure {
        let code = match self.state {
            State::Gone(code) => code,
            _ => None,
        };
        StatisticsFailure::DeviceGone(code)
    }

    /// Publishes `DeviceGone` once for the outstanding command, which also answers the requests coalesced behind it, or once per pending request flag.
    /// An outstanding read of the Changed Namespace List owes no reading of its own: its statistics page was
    /// published, so it is abandoned and the pending request flag alone is answered.
    /// The publication carries the receipt of the latest request it answers, the outstanding command's or that of
    /// a request coalesced behind it, so every request it answers reads ended. An abandoned request stays
    /// allocated until the detach, whatever its receipt reads.
    fn abandon_statistics(&mut self) {
        let owed = match self.log_page {
            LogPage::Outstanding(request, answered) => {
                self.log_page = LogPage::Abandoned(request);
                Some(self.statistics.take_request().unwrap_or(answered))
            }
            LogPage::Listing(request) => {
                self.log_page = LogPage::Abandoned(request);
                self.statistics.take_request()
            }
            LogPage::None | LogPage::Abandoned(_) => self.statistics.take_request(),
        };
        if let Some(answered) = owed {
            self.statistics.publish(answered, Err(self.gone_failure()));
        }
    }

    /// The accepted and staged counts, the latest disable read and the lease, read without changing the driver.
    #[cfg(test)]
    pub(crate) fn witness(&mut self) -> DriverWitness {
        let leased = self.lease.is_some();
        let staging = self.staging();
        DriverWitness {
            accepted: staging.accepted(),
            staged: staging.staged(),
            certified: staging.certified(),
            strays: staging.strays,
            stop: self.stop,
            leased,
        }
    }

    /// Timeout reports so far and the last `(qpair, command ID)` reported.
    pub fn timeouts(&mut self) -> (u64, Option<(usize, u16)>) {
        let staging = self.staging();
        (staging.timeouts, staging.last_timeout)
    }

    /// The stop proof for the registration, once a quiesce returned `Stopped`.
    pub fn stop_proof(&mut self) -> Option<DeviceStopped> {
        (self.state == State::Stopped)
            .then(|| self.lease.take().map(|lease| self.holder.proof(lease)))
            .flatten()
    }

    /// Detaches the stopped controller after the registration that leased it
    /// was undone. When `N::detach` returns zero, `detach` removes the driver's
    /// address from the process's attached set, drops its device-lock guard and
    /// drops the driver, and that drop frees the staging slots, any
    /// log-page request and a kept Host Identifier request.
    ///
    /// # Errors
    ///
    /// Calling `N::detach` requires a [`quiesce`](Disk::quiesce) result of [`QuiesceStatus::Stopped`] for the driver and a matching registration in `undone`. If either prerequisite fails, `detach` returns the driver in `Err`.
    /// `Err` also holds the driver when `N::detach` returns a nonzero result. The returned driver is still stopped, its address stays in the attached set and it keeps the device lock.
    #[expect(
        clippy::result_large_err,
        reason = "a refused detach hands the driver back by value for a retry; boxing it would allocate on the teardown path"
    )]
    pub fn detach(mut self, undone: &Unregistered) -> Result<(), Self> {
        if !H::DRIVER || self.state != State::Stopped || !undone.undid(self.registration) {
            return Err(self);
        }
        // SAFETY: the controller is disabled, its I/O qpair freed and the arena unregistered.
        if unsafe { N::detach(self.ctrlr.as_ptr()) } != 0 {
            return Err(self);
        }
        release(&self.address);
        self.device = None;
        self.state = State::Detached;
        Ok(())
    }

    /// Whether SPDK's cache still holds the namespace the attach accepted: the recorded namespace on the active
    /// list, the facts of its Identify structures that [`facts_hold_grown`] lists (every fact the attach decodes and
    /// reads, with NMIC bit 0, the torn-write fields and RESCAP), and every member of the facts SPDK reports for
    /// it: that it is active, with no metadata and no protection information, as every accepted namespace is. The two whole structures stay in the attach's capture as its evidence and are not
    /// held byte for byte here: the fields this compare leaves out are the namespace's allocation counts, which
    /// move while a volume is written, and the fields that neither the acceptance, the limits nor the profile
    /// reads, so a refresh in which those alone changed is no loss. The compare reads the live structures in
    /// place and allocates nothing. An admin
    /// poll can serve a Namespace Attribute Changed notice, behind which SPDK reads the namespace again in
    /// place; the driver's commands are sized from the geometry the attach accepted, and the attach refuses a
    /// namespace that carries metadata or protection information, so a driver whose
    /// namespace changed in any of them must submit nothing more. Every read is of SPDK's cache and issues no device command,
    /// and the driver's limits and advertised geometry stay as the attach formed them. Where the namespace is
    /// still the accepted one, the driver keeps the handle this read looked up and validated, and its next
    /// command goes through that handle.
    fn namespace_accepted(&mut self) -> bool {
        let (ctrlr, nsid) = (self.ctrlr, self.nsid);
        // SAFETY: the running driver's controller is attached and polled only on this thread, and no native call
        // in this block polls a queue, so its Identify data and its namespace stay live and unwritten for these
        // reads. Walks and lookups of the controller run on this thread alone.
        let (ns, read) = unsafe {
            let Some(identity) = N::controller_data(ctrlr.as_ptr()).as_ref() else {
                return false;
            };
            let Some(ns) = active_namespace_handle::<N>(ctrlr, nsid) else {
                return false;
            };
            let namespace = N::namespace_data(ns.as_ptr());
            let Some((controller, namespace)) = IdentifyRaw::live(identity, namespace) else {
                return false;
            };
            if !facts_hold_grown(&self.facts.identify, controller, namespace) {
                return false;
            }
            let mut opts = sys::spdk_nvme_io_qpair_opts::default();
            let read = N::namespace_facts(ctrlr.as_ptr(), ns.as_ptr(), &mut opts);
            (ns, read)
        };
        let (accepted, kept) = (&self.facts.identity, self.facts.identify.transfer());
        let capacity = read.sectors.checked_mul(u64::from(read.sector_size));
        let grown = capacity
            .filter(|&now| now > accepted.capacity)
            .map(|now| Grown {
                bound: accepted.capacity,
                now,
            });
        let accepts = read.active
            && (read.metadata_size, read.protection_type) == (0, 0)
            && read.max_queue_size == self.limits.io_queue_size
            && read.sector_size == accepted.sector_size
            && (capacity == Some(accepted.capacity) || grown.is_some())
            && (read.max_transfer, read.boundary) == (kept.namespace_max, kept.boundary);
        if accepts {
            self.ns = ns;
            if self.notes.grown != grown {
                self.notes.grown = grown;
                self.statistics.note(self.notes);
            }
        }
        accepts
    }

    /// Runs one native call that may invoke callbacks outside a completion
    /// poll on a running driver; a terminal staged during it, or a controller
    /// failure flag read after it, turns the driver gone, and so does the
    /// event that the unsent status leaves in the cell with no terminal.
    #[inline(always)]
    fn outside_poll(&mut self, call: impl FnOnce() -> i32) -> i32 {
        debug_assert_eq!(self.state, State::Running);
        debug_assert_eq!(self.staging().event, None);
        let before = self.staging().staged();
        let rc = call();
        // SAFETY: reads the controller's failure flag.
        let failed = unsafe { N::is_failed(self.ctrlr.as_ptr()) };
        let staging = self.staging();
        if failed || staging.staged() != before || staging.event.is_some() {
            self.outside_event();
        }
        rc
    }

    /// Latches a controller event the call staged before recording `Reset`, so the staged event is the one
    /// [`failed`](Self::failed) keeps.
    #[cold]
    #[inline(never)]
    fn outside_event(&mut self) {
        self.latch_staged_event();
        self.failed(ControllerEvent::Reset, None);
    }

    /// `failed` records the first incarnation-ending `event`. A running driver, or one gone without a code, turns gone
    /// with `code`, so the driver refuses every later submit.
    #[cold]
    #[inline(never)]
    fn failed(&mut self, event: ControllerEvent, code: Option<i32>) {
        self.event.get_or_insert(event);
        match self.state {
            State::Running | State::Gone(None) => {
                self.state = State::Gone(code);
                self.loss.latch();
                self.holder.lost(event, code);
            }
            State::Gone(Some(_)) | State::Stopping | State::Stopped | State::Detached => {}
        }
    }

    /// `drain` quiesces the driver under the holder's controller authority.
    /// During stopping, `drain` releases held reads. It calls `drive::poll_out` once when the holder reports neither
    /// disable nor loss, `quiet()` is false, and `accepted() != certified()`.
    fn drain(&mut self) -> QuiesceStatus {
        if matches!(self.state, State::Stopped | State::Detached) {
            return QuiesceStatus::Stopped;
        }
        self.state = State::Stopping;
        self.holder.turned(SeatPhase::Stopping);
        self.staging().drop_held();
        if !self.holder.disabled() {
            let open = |staging: &Staging| staging.accepted() != staging.certified();
            let quiet = |holder: &H| holder.loss_seen().is_some() || holder.quiet();
            let mut polled = Ok(());
            if !quiet(&self.holder) && open(self.staging()) {
                let (ctrlr, depth) = (self.ctrlr, self.limits.depth);
                let Some(slots) = &mut self.slots else {
                    unreachable!("slots live until the driver detaches")
                };
                // SAFETY: the controller is attached, and this thread alone uses the driver's pairs and cell.
                polled = unsafe { drive::poll_out::<N>(ctrlr, &self.pairs, slots, depth) };
                if let Err(code) = polled {
                    self.holder.lost(ControllerEvent::Reset, code);
                }
                if let Some(event) = self.staging().event {
                    self.holder.lost(event, None);
                }
            }
            let ended = polled.is_ok() && !open(self.staging());
            let failed = ended && self.staging().failed_write;
            if failed {
                self.holder.unwritten();
            }
            if (failed || quiet(&self.holder)) && self.leave(SeatPhase::Quiet) {
                self.staging().failed_write = failed;
            }
            if failed {
                return QuiesceStatus::Failed(None);
            }
            if !ended || quiet(&self.holder) {
                return QuiesceStatus::Pending;
            }
        }
        self.staging().discard();
        self.leave(SeatPhase::Drained);
        self.state = State::Stopped;
        QuiesceStatus::Stopped
    }

    fn leave(&mut self, phase: SeatPhase) -> bool {
        let rings = self.staging().rings();
        let left = self.holder.turned(phase);
        if left {
            self.slots = Some(Slots::over(1, &rings, 1));
        }
        left
    }

    /// Whether an attach authority still withholds the driver's reads and writes, until a gate pass for the own pair
    /// admits them.
    pub fn medium_withheld(&self) -> bool {
        self.medium_withheld
    }

    /// Enables reservation commands from this driver's page-verified arena before table ownership.
    /// SPDK copies payloads through its own DMA bounce buffers, whose allocations are outside the arena budget.
    /// This gate establishes arena provenance, and medium admission at a gate pass for the own pair admits reads
    /// and writes over the same range.
    ///
    /// # Errors
    ///
    /// Returns `NotVerified` unless this registration leased the device and verified every page.
    pub fn enable_reservations(
        &mut self,
        registration: &ArenaRegistration<'_>,
    ) -> Result<(), SubmitRefusal> {
        if self.own.is_none() {
            return Err(refusal(RefusalReason::NotVerified, None));
        }
        self.record_range(registration)
    }

    /// Records `registration`'s page-verified range for the reservation gate, and nothing else: no data range, no
    /// pair and no admission. A driver that holds no pair still refuses every reservation command behind it.
    ///
    /// # Errors
    ///
    /// Returns `NotVerified` unless this registration leased the device and verified every page.
    pub(super) fn record_range(
        &mut self,
        registration: &ArenaRegistration<'_>,
    ) -> Result<(), SubmitRefusal> {
        if registration.id() != self.registration || !registration.is_ready() {
            return Err(refusal(RefusalReason::NotVerified, None));
        }
        self.reservation_registered = Some(registration.range());
        Ok(())
    }

    /// Runs one Host Identifier command for the 128-bit identifier on the running driver's admin queue: Set
    /// Features of `set`'s bytes, or Get Features where `set` is `None`. Returns the request's 16 payload bytes
    /// behind a success status: the identifier sent, or the one the controller holds.
    ///
    /// The command runs with the driver's I/O qpair allocated. A terminal staged during it, or a controller failure
    /// flag read after it, turns the driver gone, as for every native call outside a completion poll, and a failed
    /// admin poll does the same.
    ///
    /// # Errors
    ///
    /// `Submit(-ENXIO)`, with no native call, for a driver that is not running, that holds an accepted command or
    /// an outstanding statistics command, or whose earlier Host Identifier command is still outstanding, and for
    /// a driver that holds a pair or an authority, whichever command is asked. The identifier a driver's pair names
    /// is set once, by the install, and a second set would leave the pair naming an identity the controller no
    /// longer holds; and the command's admin polls can serve a namespace notice, behind which no read of the
    /// namespace follows here as it follows in the install and behind a statistics poll, so a driver that can
    /// submit a command of its pair polls its admin queue through the statistics path alone. Then the
    /// failures of [`host_id_request`]. Behind `Poll` and `Timeout` the request stays allocated until the
    /// controller detached, and every later Host Identifier command of the driver refuses. A command that
    /// completes with an abort or a queue-deletion status, and a submit that SPDK refuses as gone, turn the
    /// driver gone with that event, as the statistics path does, so no later command reaches the native layer.
    #[cfg(any(test, kestrike_lab))]
    pub(super) fn host_id_command(
        &mut self,
        set: Option<[u8; 16]>,
        timeout: Duration,
    ) -> Result<[u8; 16], HostIdFailure> {
        let idle = self.state == State::Running
            && self.host_id.is_none()
            && matches!(self.log_page, LogPage::None)
            && self.staging().accepted() == 0;
        let installed = self.own.is_some() || self.authority.is_some();
        if !idle || installed {
            return Err(HostIdFailure::Submit(-libc::ENXIO));
        }
        let mut request = Box::new(AdminRequest::<16>::new());
        request.payload = set.unwrap_or_default();
        let request = NonNull::from(Box::leak(request));
        let (ctrlr, before) = (self.ctrlr, self.staging().staged());
        // SAFETY: the running driver's controller is connected with `disable_read_changed_ns_list_log_page` at 1 and
        // polled only on this thread. The checks above leave no other admin command of the driver outstanding, and
        // no I/O command accepted, so the callbacks these polls run reach `request` and the staging cell alone, and
        // the driver holds no reference into either. `request` stays allocated until its callback ran or the
        // controller detached.
        let outcome = unsafe { host_id_request::<N>(ctrlr, set.is_some(), request, timeout) };
        // SAFETY: reads the controller's failure flag.
        let failed = unsafe { N::is_failed(self.ctrlr.as_ptr()) };
        if failed || self.staging().staged() != before {
            self.outside_event();
        }
        match outcome {
            Err(failure @ (HostIdFailure::Poll(_) | HostIdFailure::Timeout)) => {
                // SPDK may still run the callback, so the request outlives the command's wait.
                self.host_id = Some(request);
                if let HostIdFailure::Poll(rc) = failure {
                    self.failed(ControllerEvent::Reset, Some(-rc));
                }
                Err(failure)
            }
            outcome @ (Ok(()) | Err(HostIdFailure::Submit(_) | HostIdFailure::Status(_))) => {
                // SAFETY: SPDK refused the submit or ran the callback, so it holds no pointer to the request, which
                // this function allocated with `Box`.
                let request = unsafe { Box::from_raw(request.as_ptr()) };
                // The controller's loss is latched as the statistics path latches it: a completion with an abort or
                // a queue-deletion status, and a submit SPDK refused as gone.
                match outcome {
                    Err(HostIdFailure::Status(status)) => {
                        if let Some(event) = ControllerEvent::of_status(DeviceStatus::Nvme(status))
                        {
                            self.failed(event, None);
                        }
                    }
                    Err(HostIdFailure::Submit(rc)) if refusal_for(rc).1 => {
                        self.failed(ControllerEvent::Reset, Some(-rc));
                    }
                    _ => {}
                }
                outcome.map(|()| request.payload)
            }
        }
    }

    /// Reads a startup canary: 4 KiB from the volume's start into the first
    /// 4 KiB of `buffer`, whose next 4 KiB must keep their guard pattern, and
    /// returns the buffer. Runs only with no command accepted and no attach
    /// authority withholding medium commands.
    ///
    /// # Errors
    ///
    /// [`CanaryError`]. On `Timeout` the device may still write the buffer,
    /// so the driver keeps it for the rest of the process and turns gone.
    /// On `Lost`, the driver keeps the buffer allocated for the rest of the process.
    #[cfg(any(test, feature = "measure"))]
    pub fn canary<'b>(
        &mut self,
        registration: &ArenaRegistration<'_>,
        mut buffer: Buffer<'b>,
        deadline: Duration,
    ) -> Result<Buffer<'b>, CanaryError> {
        const READ: u32 = 4096;
        if registration.id() != self.registration
            || !registration.is_ready()
            || self.staging().accepted() != 0
        {
            return Err(CanaryError::NotReady);
        }
        if buffer.capacity() < 2 * READ as usize {
            return Err(CanaryError::Buffer);
        }
        buffer.bytes_mut().fill(0xa5);
        let registered = registration.range();
        let memory = buffer.range(READ).map_err(|_| CanaryError::Buffer)?;
        if !within(registered, memory) {
            return Err(CanaryError::Buffer);
        }
        let device = DeviceRange::new(0, READ).map_err(|_| CanaryError::Buffer)?;
        let buffer = ManuallyDrop::new(buffer);
        // SAFETY: no reference to the buffer's bytes forms until its terminal is picked below. `buffer` stays out of
        // its pool on every exit between the submit and that terminal: the `Lost` and `Timeout` returns and an
        // unwind out of the submit or out of a pick.
        if let Err(refused) = unsafe { self.submit(Data::Read, CANARY, device, memory, true) } {
            drop(ManuallyDrop::into_inner(buffer));
            return Err(CanaryError::Refused(refused));
        }
        let (start, mut out) = (Instant::now(), Vec::with_capacity(1));
        while out.is_empty() {
            if self.state != State::Running {
                return Err(CanaryError::Lost);
            }
            if start.elapsed() > deadline {
                self.state = State::Gone(None);
                self.loss.latch();
                return Err(CanaryError::Timeout);
            }
            self.pick_completions(&mut CompletionSink::new(&mut out, 1));
        }
        let buffer = ManuallyDrop::into_inner(buffer);
        if out[0].status.classify(READ) != Classification::Success {
            self.state = State::Gone(None);
            self.loss.latch();
            return Err(CanaryError::Status(out[0].status));
        }
        if buffer.bytes()[READ as usize..2 * READ as usize]
            .iter()
            .any(|&byte| byte != 0xa5)
        {
            self.state = State::Gone(None);
            self.loss.latch();
            return Err(CanaryError::Guard);
        }
        self.registered = Some(registered);
        Ok(buffer)
    }

    /// `canary` marks the driver's own startup read, which runs before a
    /// registered arena exists.
    #[inline(always)]
    unsafe fn submit(
        &mut self,
        data: Data,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
        canary: bool,
    ) -> Result<(), SubmitRefusal> {
        if self.holder.loss_seen().is_some() || self.state != State::Running {
            return Err(self.gone_refusal());
        }
        if self.medium_withheld {
            return Err(refusal(RefusalReason::NotVerified, None));
        }
        let limits = self.limits;
        let placed = place(
            self.slice.base,
            self.slice.length,
            device.start(),
            device.end(),
        );
        let Some(at) = placed.filter(|_| {
            memory.byte_len() == device.byte_len()
                && device.byte_len() <= limits.transfer
                && device.byte_len() & (limits.sector_size - 1) == 0
        }) else {
            return Err(refusal(RefusalReason::InvalidRange, None));
        };
        if !canary {
            let Some(registered) = self.registered.filter(|_| self.ready.get()) else {
                return Err(refusal(RefusalReason::NotVerified, None));
            };
            if !within(registered, memory) {
                return Err(refusal(RefusalReason::InvalidRange, None));
            }
        }
        // SAFETY: The caller keeps `memory` exclusive to the device until the terminal or a proven stop. The checks above validate the transfer limits and, when `canary` is false, containment within the registered range.
        unsafe { self.issue(data, token, device, memory, at) }
    }

    #[cold]
    #[inline(never)]
    fn gone_refusal(&mut self) -> SubmitRefusal {
        if let Some(event) = self.holder.loss_seen() {
            self.failed(event, None);
        }
        let code = match self.state {
            State::Gone(code) => code,
            _ => None,
        };
        refusal(RefusalReason::DeviceGone, code)
    }

    /// Whether `whole_beside` other reads or more are at the device, a following read not counted: gets that wait beside each other are what one command a read helps, and behind a part a whole read ends far later than in parts.
    fn crowded(&mut self) -> bool {
        let most = AttachShape::whole_beside(self.facts.kind);
        most.is_some_and(|most| self.staging().standing(true, most) == most)
    }

    /// For device kinds with `few_writes`, `few_part` returns the part-size limit of FEW-OPEN of the volume's `write` module when at most `FewWrites::others` writes stand at the device. The limit is at least [`JOINS_FROM`]. All other cases return `None`.
    fn few_part(&mut self) -> Option<u32> {
        let few = AttachShape::facts(self.facts.kind).few_writes?;
        let standing = self.staging().standing(false, few.others + 1);
        (standing <= few.others).then(|| (self.limits.transfer / few.parts).max(JOINS_FROM))
    }

    fn long_bytes(&self) -> u32 {
        let boundary = self.facts.identify.transfer().boundary;
        let hdd = self.facts.kind == DeviceKind::Hdd;
        let room = self.part < self.limits.transfer || self.limits.depth >= LONG_PARTS;
        match hdd && boundary == 0 && room {
            true => self.limits.transfer.saturating_mul(LONG_PARTS),
            false => self.limits.transfer,
        }
    }

    /// # Safety
    ///
    /// As for [`Disk::submit_write`].
    #[cold]
    #[inline(never)]
    unsafe fn submit_long(
        &mut self,
        data: Data,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        if self.holder.loss_seen().is_some() || self.state != State::Running {
            return Err(self.gone_refusal());
        }
        if self.medium_withheld {
            return Err(refusal(RefusalReason::NotVerified, None));
        }
        let limits = self.limits;
        let placed = place(
            self.slice.base,
            self.slice.length,
            device.start(),
            device.end(),
        );
        let long = self.long_bytes();
        let Some(at) = placed.filter(|_| {
            memory.byte_len() == device.byte_len()
                && device.byte_len() <= long
                && device.byte_len() & (limits.sector_size - 1) == 0
        }) else {
            return Err(refusal(RefusalReason::InvalidRange, None));
        };
        let Some(registered) = self.registered.filter(|_| self.ready.get()) else {
            return Err(refusal(RefusalReason::NotVerified, None));
        };
        if !within(registered, memory) {
            return Err(refusal(RefusalReason::InvalidRange, None));
        }
        let (whole, shares) = (device.byte_len(), self.facts.identify.shares());
        let part = self.part;
        let fine = |word| match word < part {
            true => Cut::fine(whole, word),
            false => Cut::at_most(whole, part),
        };
        let cut = match (data, shares) {
            _ if whole > limits.transfer => Some(Cut::at_most(whole, limits.transfer)),
            (Data::Read, Some(shares)) => {
                let parts = shares.of_read(self.staging().reading(shares.gets));
                Some(Cut::within(whole, parts, part))
            }
            (Data::Write, Some(shares)) if self.lane.is_some() => {
                let parts = shares.of_write(self.staging().reading(shares.gets));
                parts.map(|parts| Cut::within(whole, parts, part))
            }
            // An `st1` volume answers a small read soon behind one command of 262,144 bytes and late behind parts of 32,768.
            (Data::Read, None) if self.lane == Some(FOLLOWING) => {
                Some(Cut::at_most(whole, limits.transfer))
            }
            (Data::Read, None) if self.lane.is_some() => Some(Cut::at_most(whole, part)),
            (Data::Read, None) if self.crowded() => Some(Cut::at_most(whole, limits.transfer)),
            // A read's parts are even with the longer ones first, since a part under 32,768 bytes joins its run on an `st1` volume where the run holds that many bytes already.
            (Data::Read, None) => Some(fine(self.read_part)),
            (Data::Write, Some(_)) => Some(Cut::at_most(whole, limits.transfer)),
            (Data::Write, None) => Some(match self.few_part() {
                // `few` is at least 32 KiB, so only the final write part can be shorter than 32 KiB. An `st1` volume counts each shorter write as a separate operation.
                Some(few) => Cut::at_most(whole, few),
                None => fine(self.write_part),
            }),
        };
        let found = cut.and_then(|cut| Some((cut, self.staging().long_pair(cut.parts)?)));
        let Some((cut, pair)) = found else {
            return Err(refusal(RefusalReason::QueueFull, None));
        };
        let parts = cut.parts;
        let (mut taken, mut refused, mut next) = (0, None, 0);
        for part in 0..parts {
            if self.state != State::Running {
                refused = Some(self.gone_refusal());
                break;
            }
            let offset = next;
            let len = cut.next(whole - offset, parts - part);
            next += len;
            let (lba, count) = (
                (at + u64::from(offset)) >> limits.sector_shift,
                len >> limits.sector_shift,
            );
            // SAFETY: `offset + len` is at most the length of `memory`.
            let payload = unsafe { memory.addr().add(offset as usize) }
                .as_ptr()
                .cast::<c_void>();
            let Some(index) = self.staging().accept_on(token.raw(), pair) else {
                unreachable!("long_pair found a free record for each part")
            };
            let Some(slots) = &self.slots else {
                unreachable!("slots live until the driver detaches")
            };
            let arg = slots.context(index);
            let (ns, qpair) = (self.ns.as_ptr(), self.pairs[pair].as_ptr());
            // SAFETY: the caller keeps `memory` exclusive to the device until the terminal or a proven stop, the
            // checks above admitted the whole range, and the context and staging outlive the command.
            let rc = self.outside_poll(|| unsafe {
                match data {
                    Data::Read => {
                        N::read(ns, qpair, payload, lba, count, Some(staging::complete), arg)
                    }
                    Data::Write => {
                        N::write(ns, qpair, payload, lba, count, Some(staging::complete), arg)
                    }
                }
            });
            if rc != 0 {
                refused = Some(self.refused_native(index, rc));
                break;
            }
            if data == Data::Read {
                let start = device.start() + u64::from(offset);
                let follows = self.lane == Some(FOLLOWING);
                (self.staging()).keep_read(index, (start, start + u64::from(len)), follows);
            }
            taken += 1;
        }
        match (taken, refused) {
            (0, Some(first)) => Err(first),
            (taken, refused) => {
                (self.staging().parts).open(token.raw(), taken, refused.is_some());
                Ok(())
            }
        }
    }

    /// # Safety
    ///
    /// `device` and `memory` passed the admission checks in [`Self::submit`]. `at` is the starting byte offset in the namespace. The caller keeps `memory` exclusive to the device until the terminal or a proven stop.
    #[inline(always)]
    unsafe fn issue(
        &mut self,
        data: Data,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
        at: u64,
    ) -> Result<(), SubmitRefusal> {
        let limits = self.limits;
        let write = data != Data::Read;
        let taken = match data {
            Data::Write if self.lane.is_some() => {
                let lane = self.lane;
                self.staging().accept_write(token.raw(), lane)
            }
            Data::Write => self.staging().accept(token.raw()),
            Data::Read => (self.staging()).accept_read(token.raw(), (device.start(), device.end())),
        };
        let index = taken.ok_or(refusal(RefusalReason::QueueFull, None))?;
        let placed = self.staging().placed(index);
        let (lba, count) = (
            at >> limits.sector_shift,
            device.byte_len() >> limits.sector_shift,
        );
        let payload = memory.addr().as_ptr().cast::<c_void>();
        if !write && self.facts.kind == DeviceKind::Nvme {
            (self.staging()).keep_read(index, (device.start(), device.end()), false);
            self.staging().held.push(Held {
                index,
                pair: placed,
                lba,
                count,
                payload,
            });
            return Ok(());
        }
        let Some(slots) = &self.slots else {
            unreachable!("slots live until the driver detaches")
        };
        let arg = slots.context(index);
        let (ns, qpair) = (self.ns.as_ptr(), self.pairs[placed].as_ptr());
        // SAFETY: the caller keeps `memory` exclusive to the device until the terminal or a proven stop; the context and staging outlive the command.
        let rc = self.outside_poll(|| unsafe {
            if write {
                N::write(ns, qpair, payload, lba, count, Some(staging::complete), arg)
            } else {
                N::read(ns, qpair, payload, lba, count, Some(staging::complete), arg)
            }
        });
        if rc == 0 {
            if !write {
                let follows = self.lane == Some(FOLLOWING);
                (self.staging()).keep_read(index, (device.start(), device.end()), follows);
            }
            return Ok(());
        }
        Err(self.refused_native(index, rc))
    }

    fn refused_native(&mut self, index: u32, rc: i32) -> SubmitRefusal {
        self.staging().refuse(index);
        let (reason, gone) = refusal_for(rc);
        if gone {
            self.failed(ControllerEvent::Reset, Some(-rc));
        }
        let reason = if self.state == State::Running {
            reason
        } else {
            RefusalReason::DeviceGone
        };
        refusal(reason, Some(-rc))
    }

    /// Sends the kept reads, the last kept first. Each has its `Ok`, so one that the library refuses stays kept, and
    /// the refusal is treated as the controller's loss, whatever its code. Want of a request refuses none: `configure`
    /// asks each pair for a request a command it may hold, and the library cuts no read in parts, since the attach
    /// refuses a namespace with a boundary and `submit` a length above the largest transfer.
    fn submit_held(&mut self) {
        while let Some(read) = self.staging().held.pop() {
            if self.state == State::Running && !self.ready.get() {
                self.state = State::Gone(Some(libc::ESTALE));
                self.loss.latch();
            }
            if self.state == State::Running {
                let rc = self.native_read(read);
                if rc == 0 {
                    continue;
                }
                self.failed(ControllerEvent::Reset, Some(-rc));
            }
            // Staging retains ownership of `read` when the controller skips submission or `native_read` returns a nonzero status.
            self.staging().held.push(read);
            return;
        }
    }

    fn native_read(&mut self, read: Held) -> i32 {
        let Some(slots) = &self.slots else {
            unreachable!("slots live until the driver detaches")
        };
        let arg = slots.context(read.index);
        let (ns, qpair) = (self.ns.as_ptr(), self.pairs[read.pair].as_ptr());
        let (payload, lba, count) = (read.payload, read.lba, read.count);
        let done: sys::spdk_nvme_cmd_cb = Some(staging::complete);
        self.outside_poll(|| unsafe { N::read(ns, qpair, payload, lba, count, done, arg) })
    }

    /// Delivers certified staged terminals, at most the sink's remaining room.
    fn deliver(&mut self, sink: &mut CompletionSink<'_>) {
        let room = sink.remaining();
        self.staging().deliver(room, |token, status| {
            let pushed = sink.push(Completion {
                token: CommandToken::from_raw(token),
                status,
            });
            // The sink's room never exceeds its vector's spare capacity, so a push within it lands.
            debug_assert!(pushed.is_ok());
        });
    }

    #[cold]
    #[inline(never)]
    fn read_removal_flag(&mut self) {
        self.picks_to_removal_read = PICKS_BEFORE_REMOVAL_READ;
        // SAFETY: While `self.state == State::Running`, the controller remains attached and `self.pci` points to its PCI device.
        if self.state == State::Running && unsafe { N::release_requested(self.pci.as_ptr()) } {
            self.failed(ControllerEvent::DeviceRequest, None);
        }
    }

    /// A staged controller event fails the controller even while its completion awaits delivery.
    fn latch_staged_event(&mut self) {
        if let Some(event) = self.staging().event {
            self.failed(event, None);
        }
    }

    /// The first mid-tenure [`ControllerEvent`] the driver observed. The event ends the incarnation, so the driver refuses every later submit; the owner quiesces it, discards the index and runs the restart sequence again.
    pub fn controller_event(&self) -> Option<ControllerEvent> {
        self.event
    }

    /// Whether the registers show the controller enabled and ready: the restart sequence's ready observation, which carries no deadline. A failed register read reads all ones, which reports the controller as not ready.
    pub fn ready(&self) -> bool {
        self.ready_status().is_some()
    }

    fn ready_status(&self) -> Option<u32> {
        if self.state != State::Running {
            return None;
        }
        // SAFETY: `ctrlr` is the controller attach connected, and a `Running` driver has not detached it; the register reads and the mask functions take no other argument and keep no pointer.
        let (cc, csts, en, rdy) = unsafe {
            let (cc, csts) = N::registers(self.ctrlr.as_ptr());
            let masks = (
                sys::spdk_sys_nvme_cc_en_mask(),
                sys::spdk_sys_nvme_csts_rdy_mask(),
            );
            (cc, csts, masks.0, masks.1)
        };
        (cc != u32::MAX && csts != u32::MAX && cc & en != 0 && csts & rdy != 0).then_some(csts)
    }

    /// The sample of the controller ahead of its first reservation command: enabled and ready, with CSTS.CFS and
    /// the library's failure flag clear.
    pub(crate) fn reach_ready(&self) -> bool {
        let Some(csts) = self.ready_status() else {
            return false;
        };
        // SAFETY: both fields of the register union are plain data over the same 32 bits.
        let fatal = unsafe { sys::spdk_nvme_csts_register { raw: csts }.bits.cfs() } != 0;
        // SAFETY: `ctrlr` is the controller attach connected, and a `Running` driver has not detached it.
        !fatal && !unsafe { N::is_failed(self.ctrlr.as_ptr()) }
    }

    /// Sends one Reservation Register with the action Unregister and the own pair's key as its current key.
    ///
    /// # Safety
    ///
    /// `token` and `memory` meet the contract of [`Disk::submit_reservation`].
    pub(crate) unsafe fn unregister_own(
        &mut self,
        token: CommandToken,
        memory: DmaRange,
        _: OwnUnregister,
    ) -> Result<(), SubmitRefusal> {
        if self.state != State::Running {
            return Err(self.gone_refusal());
        }
        let Some(own) = self.own else {
            return Err(refusal(RefusalReason::NotVerified, None));
        };
        if self.reservation_limits.is_none() {
            return Err(refusal(RefusalReason::Unsupported, None));
        }
        if memory.byte_len() != KEY_DATA_BYTES {
            return Err(refusal(RefusalReason::InvalidRange, None));
        }
        let registered = self
            .reservation_registered
            .filter(|_| self.ready.get())
            .ok_or(refusal(RefusalReason::NotVerified, None))?;
        if !within(registered, memory) {
            return Err(refusal(RefusalReason::InvalidRange, None));
        }
        let mut keys = [0; KEY_DATA_BYTES as usize];
        keys[..8].copy_from_slice(&own.key.encode().to_le_bytes());
        // SAFETY: the caller grants exclusive live memory, and its 16-byte length and registered range were checked above.
        unsafe { std::ptr::copy_nonoverlapping(keys.as_ptr(), memory.addr().as_ptr(), keys.len()) };
        let index = self
            .staging()
            .accept(token.raw())
            .ok_or(refusal(RefusalReason::QueueFull, None))?;
        let placed = self.staging().placed(index);
        let arg = self
            .slots
            .as_ref()
            .expect("slots live until detach")
            .context(index);
        let (ns, qpair) = (self.ns.as_ptr(), self.pairs[placed].as_ptr());
        // SAFETY: the contract of `Native::reservation_register` for Unregister (1) holds: the payload is the own key and zero, exclusive by the caller until its terminal or proven stop, the handles are the running controller's, and `arg` lives until the detach.
        let rc = self.outside_poll(|| unsafe {
            N::reservation_register(
                ns,
                qpair,
                memory.addr().as_ptr().cast(),
                UNREGISTER_KEY,
                PTPL_UNCHANGED,
                Some(staging::complete),
                arg,
            )
        });
        if rc == 0 {
            return Ok(());
        }
        Err(self.refused_native(index, rc))
    }
}

/// The body of the driver's two polls of one queue pair, [`SpdkDisk::poll_pair`] and [`SpdkDisk::reap_pair`],
/// which differ in their native completion poll of the pair, `$poll` of [`Native`], and in `$took`, their
/// statement on the staging cell's queue of the pair, an expression over the cell, bound to `$staging`, and the
/// native poll's result, bound to `$rc`.
///
/// The poll names `$pair` to the staging cell, makes the native poll once with `$limit`, reads the controller's
/// failure flag behind a native poll that returned no error, and takes the name back. `$took` then records the
/// poll in the cell's queue of the pair, which holds both of the pair's counts and its place in its completion
/// ring: it keeps `out - rung` at the count of the entries written to the pair's submission queue and not yet
/// rung, which [`Disk::ring`] and the picks read, and moves the place by the entries the native poll returned,
/// so the place stays at the first entry the pair's next poll checks, which the picks read through
/// [`Native::posted`]. On a device of kind `nvme`, `out - rung` also counts each read the driver accepted for
/// the pair and still keeps (`SpdkDisk::issue`): such a read has its pair and no entry in the pair's
/// submission queue, and a `ring` on a running driver tries to send it to the pair ahead of its count, as a
/// pick with room does ahead of its polls (`SpdkDisk::submit_held`). The read stays kept, with the reads
/// behind it, where the driver's registration is no longer ready, which turns the driver gone, and where the
/// native layer refuses it, which fails the driver; `ring` then polls no pair and returns 0, as it does on a
/// driver that does not run. A poll is healthy where `certify::certifies` holds for it and the cell has
/// counted no crossed terminal, one staged while the cell's poll names no pair or another pair than its
/// command's. A healthy poll certifies every staged terminal and any other poll certifies nothing. The poll
/// then fails the driver with the controller event the cell keeps from a staged status, where it keeps one,
/// and a poll that was not healthy fails the driver. The result is the native poll's result and whether the
/// poll was healthy.
///
/// The body is a macro and no function generic over the native poll, so each of the two polls expands its own
/// body, with no generic call between the poll and that body.
macro_rules! poll_pair_through {
    ($disk:ident, $pair:ident, $limit:ident, $poll:ident, |$staging:ident, $rc:ident| $took:expr) => {{
        $disk.staging().poll(Some($pair as u32));
        // SAFETY: the qpair is live: the driver that holds the controller frees it behind its proven stop
        // alone, which under a holder on another thread follows this driver's last native call (`drive`,
        // DISABLE-LAST). This thread alone polls it through the call: a running driver of such a holder
        // serves a range that reads `Lent` or `Overdue`, where the holder polls none of the range's pairs
        // (LEND-QUIET), and the driver that holds a drive's controller polls only inside `Drive::over`, for
        // its read of the drive's head while no range is lent (HEAD-ONCE). The callbacks either poll runs
        // are `staging::complete` and the controller's
        // timeout callback, `staging::timed_out` or under such a holder `drive::timed_out`, which reports
        // to the cell of the polled pair's range, this driver's cell. They write that cell alone, and none
        // frees a queue pair or polls one, which the reaping poll requires.
        let $rc = unsafe { N::$poll($disk.pairs[$pair].as_ptr(), $limit) };
        // SAFETY: reads the controller's failure flag, which only a successful poll consults.
        let failed = $rc >= 0 && unsafe { N::is_failed($disk.ctrlr.as_ptr()) };
        let $staging = $disk.staging();
        $staging.poll(None);
        $took;
        let healthy = certify::certifies($rc, failed) && $staging.crossed == 0;
        if healthy {
            $staging.certify();
        }
        if let Some(event) = $staging.event {
            $disk.failed(event, None);
        }
        if !healthy {
            $disk.failed(ControllerEvent::Reset, ($rc < 0).then_some(-$rc));
        }
        ($rc, healthy)
    }};
}

impl<N: Native, H: Holder> SpdkDisk<'_, N, H> {
    /// The ordinary poll of `pair` (`poll_pair_through`) over `spdk_nvme_qpair_process_completions`, which reaps
    /// and then rings the submission doorbell for every entry written since the last ring, so each command still
    /// out on the pair behind the poll is rung: [`Staging::took`] sets the cell's count of rung entries of the
    /// pair to its count of commands out and moves the pair's place in its completion ring by the entries the
    /// poll returned.
    #[inline(always)]
    fn poll_pair(&mut self, pair: usize, limit: u32) -> (i32, bool) {
        poll_pair_through!(self, pair, limit, process_completions, |staging, rc| {
            staging.took(pair, rc)
        })
    }

    /// The reaping poll of `pair` (`poll_pair_through`) over `spdk_nvme_qpair_reap_completions`, which rings no
    /// entry (I13). Each terminal it stages for the pair ends a command that was rung, since the device takes no
    /// entry ahead of its doorbell, so the cell's count of rung entries of the pair falls by the terminals the
    /// poll staged for the pair, and each entry the poll left unrung keeps its place in [`Disk::ring`]'s count.
    /// The count saturates at 0, where `ring` polls the pair once more. The poll takes its entries from the
    /// completion queue as the ordinary poll does, so the pair's place in its completion ring moves by the
    /// entries the poll returned ([`Staging::reaped`]).
    #[inline(always)]
    fn reap_pair(&mut self, pair: usize, limit: u32) -> (i32, bool) {
        // A poll's callbacks stage terminals and accept no command, so the pair's `out` does not rise inside the poll.
        let out = self.staging().out(pair);
        poll_pair_through!(self, pair, limit, reap_completions, |staging, rc| staging
            .reaped(pair, rc, out))
    }
}

/// The body of the driver's two picks, [`Disk::pick_completions`] and [`Disk::pick_arrived`], which differ in
/// their poll of a queue pair, `$poll`, [`SpdkDisk::poll_pair`] for the first and [`SpdkDisk::reap_pair`] for
/// the second, and in their result: nothing for the first, and for the second the sum of the counts its polls
/// returned.
///
/// The pick first fails the driver where its holder saw the controller lost ([`Holder::loss_seen`]). With room
/// in the sink, one pick in `PICKS_PER_REMOVAL_READ` then reads the device's removal flag, and each submits the
/// reads the driver holds and delivers certified terminals. Where commands then await terminals, it goes once
/// through the queue pairs, from the pair whose turn it is, and stops at the first pair with a command out that
/// it reaches with no room left in the sink or on a driver that no longer runs. It passes over a pair with a
/// command out, with no native poll, where the pick is not the one that read the removal flag, the pair holds
/// no more commands out than the staging cell's count of its rung entries, and [`Native::posted`] reads no
/// posted entry at the pair's place in its completion ring. It makes the poll `$poll` of each other pair with
/// a command out once, with a limit no larger than the sink's room or the depth. Behind a healthy poll, which
/// certified every staged terminal, the pick delivers again; any other poll certified nothing and failed the
/// driver, and the pick polls no further pair. Each delivery requires a certified terminal
/// (`certified() > 0`). Behind the pairs, a pick that passed over a pair reads the controller's failure flag
/// while the driver runs and, where the flag is set, makes the poll `$poll` of the pair it passed over last
/// once with limit 1, so a controller that failed and posts nothing still fails the driver through a poll.
/// `$none` is the pick's result where it makes no poll, and `$answer` its result behind each poll, the late
/// poll of a passed pair included, an expression over the result ahead of that poll, bound to `$taken`, and
/// the native poll's own result, bound to `$rc`.
///
/// The body is a macro and no function generic over the poll, so each of the two picks expands its own body,
/// with no generic call between the pick and that body.
macro_rules! pick_through {
    ($disk:ident, $sink:ident, $poll:ident, $none:expr, |$taken:ident, $rc:ident| $answer:expr) => {{
        $disk.drained = false;
        if let Some(event) = $disk.holder.loss_seen() {
            $disk.failed(event, None);
        }
        if $sink.remaining() == 0 {
            return $none;
        }
        let whole = $disk.picks_to_removal_read == 0;
        if whole {
            $disk.read_removal_flag();
        } else {
            $disk.picks_to_removal_read -= 1;
        }
        $disk.submit_held();
        if $disk.staging().certified() > 0 {
            $disk.deliver($sink);
        }
        if $disk.staging().accepted() == $disk.staging().staged() {
            return $none;
        }
        let pairs = $disk.pairs.len();
        let first = $disk.turn;
        $disk.turn = if first + 1 == pairs { 0 } else { first + 1 };
        let (mut polled, mut dry, mut passed) = (false, true, None);
        let mut next = first;
        let mut $taken = $none;
        for _ in 0..pairs {
            let pair = next;
            next = if pair + 1 == pairs { 0 } else { pair + 1 };
            let queue = *$disk.staging().queue(pair);
            if queue.out == 0 {
                continue;
            }
            if $sink.remaining() == 0 || $disk.state != State::Running {
                dry = false;
                break;
            }
            polled = true;
            let ring = queue.ring;
            if !whole
                && queue.out <= queue.rung
                // SAFETY: The driver keeps every completion ring allocated while it runs.
                && !unsafe { N::posted(ring.next(), ring.phase()) }
            {
                passed = Some(pair);
                continue;
            }
            let limit = $sink.remaining().min($disk.limits.depth as usize) as u32;
            let ($rc, healthy) = $disk.$poll(pair, limit);
            if $disk.staging().certified() > 0 {
                $disk.deliver($sink);
            }
            dry &= healthy && $rc.cast_unsigned() < limit.min($disk.reaps);
            $taken = $answer;
        }
        if let Some(pair) = passed
            && $disk.state == State::Running
            // SAFETY: A running driver's controller is attached.
            && unsafe { N::is_failed($disk.ctrlr.as_ptr()) }
        {
            #[allow(
                unused_variables,
                reason = "the ordinary pick's answer reads no poll's result"
            )]
            let ($rc, _) = $disk.$poll(pair, 1);
            $taken = $answer;
        }
        $disk.drained =
            polled && dry && $disk.state == State::Running && $disk.staging().certified() == 0;
        $taken
    }};
}

// SAFETY: the driver upholds I1 to I10: a refusal returns before SPDK queues
// anything; one terminal per accepted token comes from its record; SPDK
// transfers within the given range; a terminal is delivered only after a
// healthy poll observed it; picks deliver at most the sink's room and keep
// the rest staged; status passes through raw; each value owns its
// qpair, and attach refuses a second driver on one controller; a submit that
// unwinds after SPDK queued its command leaves it to the same disable proof,
// and staging keeps its token, so later picks and quiesce run unchanged.
// For the single-reach item of the `Disk` contract, I11: `single_reach`
// returns `Some` only from the driver that owns the qpair, while its
// record's S3 slot reads `SingleReach`, it holds the device lock and the
// controller reads enabled and ready with CSTS.CFS and the failure flag
// clear, and only for `own`, the pair `admit_medium` opens for.
// I12: Each successful sink push counts as the token's sole report even if the pick later unwinds. On unwind, the driver retains the remaining queued terminals for a later pick.
// I13: `pick_arrived` is the same pick over the library's reaping poll, which writes no submission doorbell of the driver's queue pairs, each made with delayed submission by the attach of the driver that holds the controller, so it reports under the rules above and leaves each entry a submit wrote unrung until the next ordinary poll of its pair: the next `pick_completions`, a `ring`, which polls each pair that holds an unrung entry, or under a holder on another thread the drain of its range (`drive::poll_out`). Each poll the pick makes is the reaping poll, the late poll of a pair it passed over included, so the pick makes no ordinary poll. The staging cell keeps, for each pair, the count of its commands out and the count of its rung entries. A reaping poll lowers its pair's count of rung entries by the terminals it staged for the pair, so `ring` counts the entries the poll left unrung and no pick passes over a pair that holds one. Either poll moves its pair's place in its completion ring by the entries it took, so a pick passes over a pair only where no entry is posted behind the last one a poll took. An entry the library wrote again for a completion it retried would stay unrung as well; the connect sets the transport's retry count to 0, so the library writes none.
// When `H::DRIVER` is true, `quiesce` reports `Stopped` after observing `CC.EN = 0` and `CSTS.RDY = 0`.
unsafe impl<N: Native, H: Holder> Disk for SpdkDisk<'_, N, H> {
    fn geometry(&self) -> DeviceGeometry {
        DeviceGeometry {
            capacity: self.slice.length,
            max_transfer: self.limits.transfer,
            block_size: self.limits.sector_size,
            queue_depth: self.limits.depth,
        }
    }

    fn reservation_limits(&self) -> Option<ReservationLimits> {
        self.reservation_limits
    }

    fn single_reach(&self) -> Option<crate::storage::SingleReach<'_>> {
        let single = self.acceptance.ownership().verdict()
            == SupplyVerdict::Accepted(Mechanism::SingleReach);
        let pci = self.acceptance.identity().pci;
        let reach = crate::bind::identity_reach(self.acceptance.kind(), pci);
        self.own
            .filter(|_| single && self.device.is_some() && self.reach_ready())
            .map(|own| crate::storage::SingleReach::stated(own, reach))
    }

    /// Installs the page-verified arena range `enable_reservations` recorded as the data range, on any driver that
    /// enabled reservations, and opens the gate an attach authority closed, when `gate` names the driver's own pair;
    /// a gate value for another pair, or a driver that never enabled reservations, keeps the gate closed. Attach
    /// refused a namespace formatted with metadata or protection information
    /// (`super::limits::NamespaceFacts::limits`, `Formatted`), so each transfer moves exactly its sector count.
    fn admit_medium(&mut self, gate: &crate::storage::Fenced) {
        if Some(gate.own()) != self.own {
            return;
        }
        if let Some(range) = self.reservation_registered {
            self.registered = Some(range);
            self.medium_withheld = false;
        }
    }

    fn check_reservation_report(
        &self,
        bytes: &[u8],
    ) -> Result<(), super::super::reservation::ReportError> {
        let (Some(limits), Some(own)) = (self.reservation_limits, self.own) else {
            return Err(super::super::reservation::ReportError::Unchecked);
        };
        check_report_identity(bytes, limits, own)
    }

    unsafe fn submit_reservation(
        &mut self,
        token: CommandToken,
        command: ReservationCommand,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        if self.holder.loss_seen().is_some() || self.state != State::Running {
            return Err(self.gone_refusal());
        }
        if self.authority.as_ref().is_some_and(|a| match command {
            ReservationCommand::Report { .. } => false,
            ReservationCommand::Register { new } => new != a.pair().key,
            ReservationCommand::Acquire { current } => current != a.pair().key,
            ReservationCommand::PreemptAndAbort(own) => own.pair() != a.pair(),
            ReservationCommand::PreemptLineage(lineage) => lineage.pair() != a.pair(),
            ReservationCommand::PreemptEnded(ended) => ended.pair() != a.pair(),
        }) {
            return Err(refusal(RefusalReason::NotVerified, None));
        }
        if self.own.is_none() {
            return Err(refusal(RefusalReason::NotVerified, None));
        }
        let limits = self
            .reservation_limits
            .ok_or(refusal(RefusalReason::Unsupported, None))?;
        if memory.byte_len() != command.len(limits) {
            return Err(refusal(RefusalReason::InvalidRange, None));
        }
        let registered = self
            .reservation_registered
            .filter(|_| self.ready.get())
            .ok_or(refusal(RefusalReason::NotVerified, None))?;
        if !within(registered, memory) {
            return Err(refusal(RefusalReason::InvalidRange, None));
        }
        if !matches!(command, ReservationCommand::Report { .. }) {
            let mut expected = [0; 16];
            command.encode(&mut expected);
            // SAFETY: the caller grants exclusive live memory, and its 16-byte length and registered range were checked above.
            let payload = unsafe { std::slice::from_raw_parts(memory.addr().as_ptr(), 16) };
            if payload != expected {
                return Err(refusal(RefusalReason::NotVerified, None));
            }
        }
        let index = self
            .staging()
            .accept(token.raw())
            .ok_or(refusal(RefusalReason::QueueFull, None))?;
        let placed = self.staging().placed(index);
        let arg = self
            .slots
            .as_ref()
            .expect("slots live until detach")
            .context(index);
        let (ns, qpair, payload) = (
            self.ns.as_ptr(),
            self.pairs[placed].as_ptr(),
            memory.addr().as_ptr().cast::<c_void>(),
        );
        // SAFETY: the caller holds exclusive registered DMA memory and its token until terminal or proven stop. Stable staging contexts outlive all callbacks.
        let rc = self.outside_poll(|| unsafe {
            match command {
                ReservationCommand::Register { .. } => N::reservation_register(
                    ns,
                    qpair,
                    payload.cast(),
                    REGISTER_KEY,
                    PTPL_UNCHANGED,
                    Some(staging::complete),
                    arg,
                ),
                ReservationCommand::Report { .. } => N::reservation_report(
                    ns,
                    qpair,
                    payload,
                    memory.byte_len(),
                    Some(staging::complete),
                    arg,
                ),
                ReservationCommand::Acquire { .. } => N::reservation_acquire(
                    ns,
                    qpair,
                    payload.cast(),
                    ACQUIRE,
                    EXCLUSIVE_ACCESS,
                    Some(staging::complete),
                    arg,
                ),
                ReservationCommand::PreemptAndAbort(_) | ReservationCommand::PreemptLineage(_) => {
                    N::reservation_acquire(
                        ns,
                        qpair,
                        payload.cast(),
                        PREEMPT_ABORT,
                        EXCLUSIVE_ACCESS,
                        Some(staging::complete),
                        arg,
                    )
                }
                ReservationCommand::PreemptEnded(_) => N::reservation_acquire(
                    ns,
                    qpair,
                    payload.cast(),
                    PREEMPT,
                    EXCLUSIVE_ACCESS,
                    Some(staging::complete),
                    arg,
                ),
            }
        });
        if rc == 0 {
            return Ok(());
        }
        Err(self.refused_native(index, rc))
    }

    unsafe fn submit_read(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        if device.byte_len() > self.read_part {
            // SAFETY: The caller keeps `memory` exclusive to the device until the terminal or a proven stop.
            return unsafe { self.submit_long(Data::Read, token, device, memory) };
        }
        // SAFETY: the caller's contract.
        unsafe { self.submit(Data::Read, token, device, memory, false) }
    }

    unsafe fn submit_write(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        let shared = self.lane.is_some() && self.facts.identify.shares().is_some();
        if shared || device.byte_len() > self.write_part {
            // SAFETY: The caller keeps `memory` exclusive to the device until the terminal or a proven stop.
            return unsafe { self.submit_long(Data::Write, token, device, memory) };
        }
        // SAFETY: the caller's contract.
        unsafe { self.submit(Data::Write, token, device, memory, false) }
    }

    unsafe fn submit_write_list(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        pieces: &[DmaRange],
    ) -> Result<(), SubmitRefusal> {
        const PAGE: usize = super::super::config::IO_UNIT;
        if self.holder.loss_seen().is_some() || self.state != State::Running {
            return Err(self.gone_refusal());
        }
        if self.medium_withheld {
            return Err(refusal(RefusalReason::NotVerified, None));
        }
        let Some(registered) = self.registered.filter(|_| self.ready.get()) else {
            return Err(refusal(RefusalReason::NotVerified, None));
        };
        let limits = self.limits;
        let last = pieces.len().wrapping_sub(1);
        let listed = pieces.iter().enumerate().all(|(nth, piece)| {
            let start = piece.addr().as_ptr().addr();
            let end = start + piece.byte_len() as usize;
            let aligned = if nth == 0 { 4 } else { PAGE };
            within(registered, *piece)
                && piece.byte_len() > 0
                && start.is_multiple_of(aligned)
                && (nth == last || end.is_multiple_of(PAGE))
        });
        let total: u64 = pieces.iter().map(|piece| u64::from(piece.byte_len())).sum();
        let placed = place(
            self.slice.base,
            self.slice.length,
            device.start(),
            device.end(),
        );
        let Some(at) = placed.filter(|_| {
            !pieces.is_empty()
                && pieces.len() <= staging::LIST_PIECES
                && listed
                && total == u64::from(device.byte_len())
                && device.byte_len() <= limits.transfer
                && device.byte_len() & (limits.sector_size - 1) == 0
        }) else {
            return Err(refusal(RefusalReason::InvalidRange, None));
        };
        let (lba, count) = (
            at >> limits.sector_shift,
            device.byte_len() >> limits.sector_shift,
        );
        let boundary = self.facts.identify.transfer().boundary;
        let crosses = boundary != 0
            && (lba & u64::from(boundary - 1)) + u64::from(count) > u64::from(boundary);
        if crosses || pieces.len() >= usize::from(self.segments) {
            return Err(refusal(RefusalReason::Unsupported, None));
        }
        let lane = self.lane;
        let taken = self.staging().accept_write(token.raw(), lane);
        let index = taken.ok_or(refusal(RefusalReason::QueueFull, None))?;
        let placed = self.staging().placed(index);
        let listed = pieces
            .iter()
            .map(|piece| (piece.addr().as_ptr().cast::<c_void>(), piece.byte_len()));
        self.staging().list(index, listed);
        let Some(slots) = &self.slots else {
            unreachable!("slots live until the driver detaches")
        };
        let arg = slots.context(index);
        let (ns, qpair) = (self.ns.as_ptr(), self.pairs[placed].as_ptr());
        let list: (
            sys::spdk_nvme_req_reset_sgl_cb,
            sys::spdk_nvme_req_next_sge_cb,
        ) = (Some(staging::reset_list), Some(staging::next_piece));
        // SAFETY: The caller keeps each piece mapped and its bytes unchanged until terminal completion or a proven stop. Each piece lies within `registered`. The first start is 4-byte aligned; later starts and all nonfinal ends are `PAGE`-aligned. The callback context, staged list, and staging storage outlive the command.
        let rc = self.outside_poll(|| unsafe {
            N::writev(ns, qpair, lba, count, Some(staging::complete), arg, list)
        });
        if rc == 0 {
            return Ok(());
        }
        Err(self.refused_native(index, rc))
    }

    fn long_write(&self) -> u32 {
        self.long_bytes()
    }

    fn long_read(&self) -> u32 {
        self.long_bytes()
    }

    /// The driver's pick (`pick_through`) over the ordinary poll of a pair (`poll_pair`), whose native poll,
    /// `spdk_nvme_qpair_process_completions`, reaps and then rings the submission doorbell for entries written
    /// since the last ring. The pick polls no admin queue:
    /// [`quiesce`](Disk::quiesce) and [`service`](Disk::service) of the driver that holds the controller
    /// handle it.
    #[expect(
        clippy::unused_unit,
        reason = "the shared body takes the unit as this pick's answer"
    )]
    fn pick_completions(&mut self, sink: &mut CompletionSink<'_>) {
        pick_through!(self, sink, poll_pair, (), |taken, rc| ())
    }

    /// The driver's pick (`pick_through`) over the reaping poll of a pair (`reap_pair`), whose native poll,
    /// `spdk_nvme_qpair_reap_completions`, releases no submission
    /// on the driver's I/O queue pairs. The attach of the driver that holds the controller made each of them
    /// with delayed submission (`configure`, which alone makes a queue pair), and a driver whose holder is
    /// another thread serves pairs of that attach. Each stays live until the holding driver's proven stop.
    /// While this driver can call the native layer no other thread polls a pair this driver has a command on:
    /// such a holder polls a lent pair only behind its driver's drop (`drive`, LEND-QUIET). The callbacks a
    /// poll runs neither free a pair nor poll one. The poll writes the completion queue's head doorbell as any
    /// poll does and no submission doorbell: an entry a submit wrote since the pair's last ordinary poll stays
    /// unrung (I13), and so would one the library wrote again inside the poll for a completion it retried.
    /// The connect of each controller a driver serves, its own or its holder's, sets the transport's retry
    /// count to 0 (`connect_entry`), so the library writes no command again. Each poll lowers the staging cell's
    /// count of its pair's rung entries by the terminals it staged for the pair, so a [`ring`](Disk::ring) behind
    /// the pick polls each pair that holds an unrung entry and counts those entries. Each poll also moves its
    /// pair's place in its completion ring by the entries it took, as the ordinary poll does. On a device of
    /// kind `nvme` the pick sends the reads the driver held to their pair, as the ordinary pick does, and rings
    /// none of them. The fail on a loss the holder saw, the pass over a pair with no entry posted, certification
    /// with its bar on a crossed terminal, the failure flag, a staged controller event and `drained` are the
    /// ordinary pick's. A pair that holds an unrung entry is not passed over: the pick reaps it and leaves the
    /// entry unrung. The late poll of a pair the pick passed over is the reaping poll as well. The count is the
    /// sum of the counts its polls returned, that late poll's included, the entries they took from the
    /// completion queues: a pick that made no poll counts 0, a poll that returned an error adds 0, and a terminal
    /// that an earlier pick took and this one delivers adds nothing.
    fn pick_arrived(&mut self, sink: &mut CompletionSink<'_>) -> usize {
        pick_through!(self, sink, reap_pair, 0, |taken, rc| taken
            + usize::try_from(rc).unwrap_or(0))
    }

    fn drained(&self) -> bool {
        self.drained
    }

    fn service(&mut self) {
        if H::DRIVER {
            self.serve_statistics();
        }
    }

    fn service_waits(&self) -> bool {
        matches!(
            self.log_page,
            LogPage::Outstanding(..) | LogPage::Listing(_)
        )
    }

    fn statistics_handle(&self) -> Option<StatisticsHandle> {
        H::DRIVER.then(|| StatisticsHandle(Arc::clone(&self.statistics)))
    }

    fn ring(&mut self) -> u32 {
        if let Some(event) = self.holder.loss_seen() {
            self.failed(event, None);
        }
        if self.state != State::Running {
            return 0;
        }
        self.submit_held();
        let mut sent = 0;
        for pair in 0..self.pairs.len() {
            let queue = self.staging().queue(pair);
            let kept = queue.out.saturating_sub(queue.rung);
            if kept > 0 && self.state == State::Running {
                self.poll_pair(pair, self.limits.depth);
                sent += kept;
            }
        }
        sent
    }

    fn lost(&self) -> bool {
        matches!(self.state, State::Gone(_)) || self.holder.loss_seen().is_some()
    }

    fn loss_word(&self) -> Option<super::super::disk::LossWord> {
        Some(self.holder.word(self.loss.word()))
    }

    fn attach_facts(&self) -> Option<&AttachFacts> {
        Some(&self.facts)
    }

    fn write_lane(&mut self, lane: Option<(u32, u64)>) {
        self.lane = lane;
    }

    /// Starts the controller disable on the first call, reporting `Failed`
    /// when SPDK refused to start it, and on later calls reports `Stopped`
    /// once the register reads prove it; until then, a removed controller
    /// included, every later call reports `Pending`.
    fn quiesce(&mut self) -> QuiesceStatus {
        self.quiesced(true)
    }
}

impl<N: Native, H: Holder> SpdkDisk<'_, N, H> {
    pub(super) fn disable_shown(&self) -> bool {
        self.stop.is_some_and(|report| report.proven)
    }

    pub(super) fn quiesced(&mut self, frees: bool) -> QuiesceStatus {
        if !H::DRIVER {
            return self.drain();
        }
        match self.state {
            State::Stopped | State::Detached => return QuiesceStatus::Stopped,
            State::Running | State::Gone(_) => {
                // SAFETY: starts the controller disable; callbacks reach only the staging cell, the outstanding log-page request and a kept Host Identifier request, each of which stays allocated until the detach.
                let started = unsafe { Self::start_disable(self.ctrlr) };
                self.state = State::Stopping;
                return started;
            }
            State::Stopping => {}
        }
        #[cfg(test)]
        if let Some(stall) = self.stall.take() {
            stall();
        }
        if !self.disable_shown() {
            // SAFETY: advances the disable state machine and reads the registers
            // of the attached controller; the masks come from the native layout.
            self.stop = Some(unsafe { Self::disable_step(self.ctrlr) });
        }
        if !self.disable_shown() || !frees {
            return QuiesceStatus::Pending;
        }
        // SAFETY: the controller is disabled, so it no longer reads the queues or the arena; freeing aborts every record, which the discard below supersedes.
        (self.pairs.iter()).for_each(|pair| _ = unsafe { N::free_io_qpair(pair.as_ptr()) });
        self.staging().discard();
        self.state = State::Stopped;
        self.abandon_statistics();
        self.statistics.stop();
        QuiesceStatus::Stopped
    }
}

/// Feature identifier of the Host Identifier, for Get Features and Set Features.
const HOST_IDENTIFIER: u8 = 0x81;
/// For Host Identifier Get Features and Set Features, bit 0 of cdw11 (EXHID) selects the 128-bit extended host
/// identifier.
const EXTENDED_HOST_ID: u32 = 1;

/// Submits one Host Identifier command for the 128-bit identifier with `request`, Set Features of the request's
/// 16 payload bytes where `set` holds and Get Features into them otherwise, and polls the admin queue until the
/// command's callback ran or `timeout` passed. `Ok` means the command completed with a success status.
///
/// The wait polls the admin queue at least once and checks `timeout` after each poll, so one poll that SPDK holds
/// while it services an asynchronous event extends the wait by that poll's duration.
///
/// # Errors
///
/// `Submit` when SPDK refuses the submit, `Poll` when an admin poll fails, `Timeout` when the command stays
/// outstanding past `timeout`, and `Status` when the command completes with an error status. Behind `Poll` and
/// `Timeout` SPDK may still run the request's callback.
///
/// # Safety
///
/// `ctrlr` is connected and polled only on this thread, and no other admin command of the driver is
/// outstanding. Where `N`'s admin poll runs SPDK's notice handler, `ctrlr` is connected with
/// `disable_read_changed_ns_list_log_page` at 1. `request` is live and was never submitted, and its status is
/// `None`: the wait reads any status as this command's completion. `request` stays allocated at this address until its callback
/// ran or the controller detached, which behind `Err(Poll(_))` and `Err(Timeout)` is past this call's return: the
/// caller frees it behind `Ok`, `Err(Submit(_))` and `Err(Status(_))` alone. From the submit until the callback ran or a
/// detach succeeded, SPDK writes the request through the pointers of the submit: a Get Features' payload, which
/// SPDK copies in ahead of the callback, and the status, which `admin_done` records; and, where the caller registered the
/// driver's timeout callback, the staging cell. The caller holds no reference into either during any native call that
/// can complete the command, in this call and, behind `Err(Poll(_))` and `Err(Timeout)`, after it. No callback SPDK runs inside these polls fails, resets or
/// disconnects `ctrlr`.
pub(super) unsafe fn host_id_request<N: Native>(
    ctrlr: NonNull<sys::spdk_nvme_ctrlr>,
    set: bool,
    request: NonNull<AdminRequest<16>>,
    timeout: Duration,
) -> Result<(), HostIdFailure> {
    // SAFETY: the caller's contract keeps `request` live, and nothing was submitted with it yet, so no native call
    // writes it during this read.
    let unsubmitted = unsafe { (*request.as_ptr()).status.is_none() };
    debug_assert!(unsubmitted, "a Host Identifier request is submitted once");
    // SAFETY: the caller's contract keeps `request` live.
    let (payload, len, callback, arg) = unsafe { AdminRequest::command(request) };
    let (ctrlr, feature) = (ctrlr.as_ptr(), HOST_IDENTIFIER);
    // SAFETY: the caller's contract keeps the payload and the argument allocated until the callback ran.
    let rc = unsafe {
        match set {
            true => N::set_feature(
                ctrlr,
                feature,
                EXTENDED_HOST_ID,
                payload,
                len,
                callback,
                arg,
            ),
            false => N::get_feature(
                ctrlr,
                feature,
                EXTENDED_HOST_ID,
                payload,
                len,
                callback,
                arg,
            ),
        }
    };
    if rc != 0 {
        return Err(HostIdFailure::Submit(rc));
    }
    let start = Instant::now();
    loop {
        // SAFETY: the caller's contract.
        let polled = unsafe { N::process_admin_completions(ctrlr) };
        if polled < 0 {
            return Err(HostIdFailure::Poll(polled));
        }
        // SAFETY: the callback writes `request` only inside a native call on this thread, and none runs here.
        if unsafe { (*request.as_ptr()).status.is_some() } || start.elapsed() >= timeout {
            break;
        }
    }
    // SAFETY: as above.
    match unsafe { (*request.as_ptr()).status } {
        None => Err(HostIdFailure::Timeout),
        Some(status) if DeviceStatus::Nvme(status).classify(16) != Classification::Success => {
            Err(HostIdFailure::Status(status))
        }
        Some(_) => Ok(()),
    }
}

/// Reads the controller's extended host identifier by Get Features into `request` and refuses unless the command
/// succeeds and the identifier equals `exhid`, the one the controller was connected with. Attach runs it before it
/// allocates the I/O qpair, so before any reservation command, with `timeout` set to the admin timeout. The driver
/// binds no controller reset or reconnect, so every reservation command of a driver runs under the confirmed host
/// ID.
///
/// The wait polls the admin queue at least once and checks `timeout` after each poll, so one poll that SPDK holds
/// while it services an asynchronous event extends the wait by that poll's duration.
///
/// # Errors
///
/// `HostIdMismatch` when the command succeeds with another identifier. `HostIdUnconfirmed` with `Submit` when SPDK
/// refuses the submit, `Poll` when an admin poll fails, `Timeout` when the command stays outstanding past `timeout`,
/// and `Status` when the command completes with an error status.
///
/// # Safety
///
/// `ctrlr` is connected and polled only on this thread, and no other application-submitted admin command is
/// outstanding, so during these polls SPDK writes application memory only in `request`: its payload, and its status
/// through `admin_done`.
/// No callback SPDK runs inside these polls fails, resets or disconnects `ctrlr`.
/// When `N`'s admin poll runs SPDK's notice handler, the caller must connect `ctrlr` with
/// `disable_read_changed_ns_list_log_page` set to 1. When SPDK's notice handler processes a Namespace Attribute
/// Changed notice, SPDK skips the Changed Namespace List read.
/// `request` points to a live, unsubmitted `AdminRequest<16>` whose status is `None` and that stays allocated
/// until its callback ran or the
/// controller detached; the callback runs inside the submit, an admin poll or a detach on this thread. These are
/// the duties [`host_id_request`] states, each of which this contract passes on.
unsafe fn confirm_host_id<N: Native>(
    ctrlr: NonNull<sys::spdk_nvme_ctrlr>,
    exhid: Exhid,
    request: NonNull<AdminRequest<16>>,
    timeout: Duration,
) -> Result<(), SpdkAttachError> {
    use SpdkAttachError::HostIdUnconfirmed as Unconfirmed;
    // SAFETY: the caller's contract, which is the request's.
    unsafe { host_id_request::<N>(ctrlr, false, request, timeout) }.map_err(Unconfirmed)?;
    // SAFETY: the callback ran, and it writes `request` only inside a native call on this thread; none runs here.
    match unsafe { (*request.as_ptr()).payload } == exhid.bytes() {
        true => Ok(()),
        false => Err(SpdkAttachError::HostIdMismatch),
    }
}

/// Returns the handle for `nsid` on `ctrlr` and the controller's default I/O qpair options if SPDK's cached copy of
/// the namespace still matches the accepted values: `nsid` is on SPDK's active namespace list, and a fresh
/// Identify capture of the cached page and a facts read equal `accepted_raw` and `accepted_facts`. Changes to other
/// namespace IDs leave the result unchanged. Both reads use SPDK's cached values.
///
/// # Errors
///
/// `Identity(IdentityPart::Namespace)` when SPDK returns no controller data, `nsid` is outside the active list, the
/// lookup answers null, SPDK returns no namespace data, or the capture or the facts differ from the accepted values.
///
/// # Safety
///
/// `ctrlr` is connected and exclusive to this thread through the call, so walks and lookups of it run on this
/// thread alone and the Identify structures stay unwritten while the read copies them.
unsafe fn namespace_unchanged<N: Native>(
    ctrlr: NonNull<sys::spdk_nvme_ctrlr>,
    nsid: u32,
    accepted_raw: &IdentifyRaw,
    accepted_facts: NamespaceFacts,
) -> Result<(NonNull<sys::spdk_nvme_ns>, sys::spdk_nvme_io_qpair_opts), SpdkAttachError> {
    let changed = || SpdkAttachError::Identity(IdentityPart::Namespace);
    // SAFETY: the caller keeps `ctrlr` attached and exclusive to this thread, and no native call in this block polls
    // a queue, so its controller data and namespace stay live and unwritten for these reads.
    unsafe {
        let data = N::controller_data(ctrlr.as_ptr());
        let identity = data.as_ref().ok_or_else(changed)?;
        let ns = active_namespace_handle::<N>(ctrlr, nsid).ok_or_else(changed)?;
        let raw = IdentifyRaw::capture(identity, N::namespace_data(ns.as_ptr()), nsid);
        if raw.as_ref() != Some(accepted_raw) {
            return Err(changed());
        }
        let mut opts = sys::spdk_nvme_io_qpair_opts::default();
        if N::namespace_facts(ctrlr.as_ptr(), ns.as_ptr(), &mut opts) != accepted_facts {
            return Err(changed());
        }
        Ok((ns, opts))
    }
}

/// Returns the handle of `nsid` when `ctrlr` lists `nsid` as active and the lookup returns a non-null pointer.
///
/// # Safety
///
/// `ctrlr` is connected, and the caller keeps it exclusive from the walk through the lookup: the walk reads the
/// namespace tree, and the lookup can insert a node for an in-range ID.
unsafe fn active_namespace_handle<N: Native>(
    ctrlr: NonNull<sys::spdk_nvme_ctrlr>,
    nsid: u32,
) -> Option<NonNull<sys::spdk_nvme_ns>> {
    // SAFETY: the caller keeps `ctrlr` attached and exclusive to this thread during namespace enumeration and lookup.
    unsafe {
        let first = N::first_active_namespace(ctrlr.as_ptr());
        let listed = namespace_listed(nsid, first, |id| {
            N::next_active_namespace(ctrlr.as_ptr(), id)
        });
        listed
            .then(|| N::namespace(ctrlr.as_ptr(), nsid))
            .and_then(NonNull::new)
    }
}
