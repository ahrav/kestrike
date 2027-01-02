//! [`connect_restart`] and [`connect_fresh`] attach the controller for the failover sequences' device steps through
//! [`SpdkDisk::attach_restart`] and [`SpdkDisk::attach`], read its registers for CC.EN and CSTS.RDY
//! ([`SpdkDisk::ready`]), then map and verify the arena registration and enable the driver's reservation commands
//! over it ([`ready`]). A step that fails after the attach returns the
//! attached driver with the failure, so its caller ends it through [`stop`] like any other attached driver; a fencer's
//! table that still owns a command ends through [`stop_table`]. For tests and under the lab cfg, a caller whose
//! stage attached its controller ahead of the records connects through the installs of the `withheld` module, which
//! attach nothing and answer the same [`Connected`].
//!
//! PROVEN-STOP (`NoPredecessorEffectAfterFB`): [`stop`] quiesces the controller until it reports `Stopped`,
//! takes the stop proof, records the device stopped in the registration, unregisters the arena under a
//! watchdog and detaches. A stop that stays unproven parks the thread with the controller attached and the arena
//! registered (`hold`), since a command the controller still owns may write its buffer.

use std::fmt::Display;
use std::io::Write;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use super::disk::drive::{Leased, Lent};
use super::disk::{SpdkAttachError, SpdkConfig, SpdkDisk};
use super::native::Native;
use crate::bind::{DeviceLock, Host, Metadata, OwnerLock};
use crate::failover::record::LocalRecord;
use crate::native::{
    ArenaRegistration, Kept, RegistrationError, Reserved, Supervisor, Unregistered, Watchdog,
    write_signals_blocked,
};
use crate::storage::device::evidence::Pair;
use crate::storage::device::{
    CommandTable, DeviceAcceptance, Disk, QuiesceProgress, QuiesceStatus, ReservationLimits,
    SubmitRefusal,
};

/// Why a connect produced no ready driver: the attach refused, or a readiness step failed after it, with the
/// attached driver handed back for its stop. The error boxes that driver, so the error variant stays small.
#[derive(Debug)]
pub enum ConnectError<D> {
    Attach(SpdkAttachError),
    /// After the attach, the controller's registers read CC.EN or CSTS.RDY clear or CSTS.CFS set, a register read
    /// failed, or the library's failure flag read set: the readiness sample the install on a withheld attachment
    /// takes. An
    /// install on a withheld attachment also answers it for a driver that left the running state under its Host
    /// Identifier commands.
    Controller(Box<D>),
    Unready(Box<D>, Unready),
}

/// A connect's result: the ready driver and the pair its controller connected with, or why it failed.
///
/// A connect does the device work that precedes the first reservation command: the attach under an authority or,
/// where the caller's stage attached the controller ahead of the records, the install of the authority on that
/// attachment. That withheld attach is the one device work ahead of the records (the WITHHELD invariant of the
/// `withheld` module): it resets and connects this host's own controller, with no host identifier, no reservation
/// command and no read or write. A connect
/// returns `Ok` once the controller
/// reports ready with the pair's host ID set and confirmed and with every command of the driver ended; for a restart,
/// `restart::Device::ready` also requires every request of the earlier incarnation to have completed at the card.
///
/// The caller ties the connect to its sequence: an `Ok` driver is the controller of the volume the local record the
/// sequence checked binds, connected under that record's pair, so the caller builds the closure over the owner lock
/// the sequence's local records read, for the restart, the takeover and the fresh path alike. The driver also
/// submits only from buffers of the arena the fencer builds its table over. The fencer checks the host ID and the
/// issuer pair, which identify no volume, and it checks no arena.
///
/// On [`ConnectError::Attach`] the connect keeps what its partial attach acquired: it ends those resources, and a
/// controller that stays attached, as [`SpdkAttachError`] describes, remains with the connect's caller; the SPDK
/// connectors park the thread in that case. A fencer whose connect returned that error holds no driver and says
/// so in its release, and the incarnation hands its caller's stop a custody that says the connect ran and refused
/// (`host::incarnation::Held::Refused`), on every exit: that stop settles or proves the controller the connect
/// kept, and a park follows only its `Ok`. On [`ConnectError::Unready`] the attached driver comes back for its stop.
pub type Connected<D> = Result<(D, Pair), ConnectError<D>>;

pub struct Compared(());

impl Compared {
    #[cfg(test)]
    pub(crate) fn assumed() -> Self {
        Self(())
    }
}

pub type SingleConnected<D> = Result<(D, Pair, Compared), ConnectError<D>>;

/// The readiness step of the arena registration or the driver that failed after the attach.
#[derive(Debug)]
pub enum Unready {
    Map(RegistrationError),
    Verify(RegistrationError),
    Reservations(SubmitRefusal),
    /// The install of an authority on a withheld attachment refused, with the refusal its checks share with the
    /// standing attach. The driver that comes back holds no authority and withholds the medium.
    /// A fencer takes that driver and keeps this refusal as the cause of the ready step that fails behind it.
    Install(SpdkAttachError),
}

/// Maps and verifies `registration` and enables `disk`'s reservation commands over it, in that order.
///
/// # Errors
///
/// The first step that failed.
pub fn ready<N: Native>(
    registration: &mut ArenaRegistration<'_>,
    disk: &mut SpdkDisk<'_, N>,
) -> Result<(), Unready> {
    registration.map().map_err(Unready::Map)?;
    registration.verify().map_err(Unready::Verify)?;
    disk.enable_reservations(registration)
        .map_err(Unready::Reservations)
}

/// The same-host restart's connect: [`SpdkDisk::attach_restart`] under `record`, then [`ready`]. `registration` is
/// the unmapped registration the driver leases. The caller reads `record` through the `lock` the restart's
/// `LocalSource` reads, and it must be the record the restart checks at its step 2: the same binding and pair. The
/// fencer's host-ID step compares the host ID alone, and the attach checks the record's instance and volume against
/// the mappings file, which must be current for the host's instance and boot. The attach then refuses a device entry
/// whose recorded identity, recorded namespace ID or recorded geometry the driver's rules refuse, each ahead of the
/// device lock and the native connect.
///
/// Between the attach and [`ready`], [`SpdkDisk::ready`] must report the controller enabled and ready.
///
/// # Errors
///
/// `connect_restart` returns [`ConnectError::Attach`] with the refusal when the attach fails.
/// [`ConnectError::Controller`] and [`ConnectError::Unready`] carry the attached driver.
pub fn connect_restart<'l, N: Native>(
    host: &Host,
    lock: &'l OwnerLock,
    registration: &mut ArenaRegistration<'_>,
    config: SpdkConfig,
    record: LocalRecord,
    limits: ReservationLimits,
) -> Connected<SpdkDisk<'l, N>> {
    let disk = attach_or_hold(registration, |registration| {
        SpdkDisk::attach_restart(host, lock, registration, config, record, limits)
    })
    .map_err(ConnectError::Attach)?;
    readied(disk, registration)
}

/// The single-reach restart's connect: [`SpdkDisk::attach_single_restart`] under `record` and the shard record's
/// `reach`, then [`ready`], with the obligations of [`connect_restart`].
///
/// # Errors
///
/// As for [`connect_restart`].
pub fn connect_single_restart<'l, N: Native>(
    host: &Host,
    lock: &'l OwnerLock,
    registration: &mut ArenaRegistration<'_>,
    config: SpdkConfig,
    held: (
        LocalRecord,
        crate::storage::device::Reach,
        &crate::bind::NvmeBinding,
    ),
    limits: ReservationLimits,
) -> SingleConnected<SpdkDisk<'l, N>> {
    let (record, reach, built) = held;
    let disk = attach_or_hold(registration, |registration| {
        let held = (record, reach, built);
        SpdkDisk::attach_single_restart(host, lock, registration, config, held, limits)
    })
    .map_err(ConnectError::Attach)?;
    compared(readied(disk, registration))
}

pub(super) fn compared<D>(connected: Connected<D>) -> SingleConnected<D> {
    connected.map(|(disk, pair)| (disk, pair, Compared(())))
}

pub struct FreshAdmission {
    authority: crate::bind::AttachAuthority,
    config: SpdkConfig,
}

impl FreshAdmission {
    pub fn entry(&self) -> &crate::bind::NvmeBinding {
        self.authority.mapped()
    }

    pub(crate) fn pair(&self) -> crate::storage::device::evidence::Pair {
        self.authority.pair()
    }

    pub(super) fn opened(self) -> (crate::bind::AttachAuthority, SpdkConfig) {
        (self.authority, self.config)
    }

    #[cfg(test)]
    pub(crate) fn of(authority: crate::bind::AttachAuthority, config: SpdkConfig) -> Self {
        Self { authority, config }
    }

    #[cfg(test)]
    pub(crate) fn queue_pairs(&self) -> u32 {
        self.config.queue_pairs
    }
}

/// The single-reach fresh sequence's admission ahead of its bump: the assignment's authentication and the checks of
/// the local record the fresh path persisted, its instance, mapped volume and zone through `metadata`, as
/// [`SpdkDisk::attach`] runs them before its connect.
///
/// # Errors
///
/// In this order: `SpdkAttachError::Config` for an invalid `config`;
/// `SpdkAttachError::Authority(AdmissionError::Binding)` for a shared `reach`; `SpdkAttachError::Authority` with the
/// admission's refusal; `SpdkAttachError::Authority(AdmissionError::Binding)` when the mapping's reach differs from
/// the `reach` argument; `SpdkAttachError::Identity(IdentityPart::Namespace)` for a mapped namespace ID of 0 or
/// 0xFFFFFFFF; `SpdkAttachError::Identity` with the part of the recorded identity that `recorded_identity` refuses;
/// `SpdkAttachError::AlreadyAttached` when a driver of this process holds the mapped address;
/// `SpdkAttachError::KernelBinding` when the mapped address is not bound to `vfio-pci`.
pub fn admit_fresh(
    host: &Host,
    lock: &OwnerLock,
    metadata: &dyn Metadata,
    config: SpdkConfig,
    reach: crate::storage::device::Reach,
) -> Result<FreshAdmission, SpdkAttachError> {
    admitted_over(host, lock, metadata, (config, reach), None)
}

pub(super) fn admitted_over(
    host: &Host,
    lock: &OwnerLock,
    metadata: &dyn Metadata,
    (config, reach): (SpdkConfig, crate::failover::records::Reach),
    withheld: Option<&crate::bind::NvmeBinding>,
) -> Result<FreshAdmission, SpdkAttachError> {
    let admitted = admit_lent(host, lock, metadata, config, reach)?;
    let mapped = admitted.entry();
    super::disk::unattached(mapped, withheld)?;
    if host.driver(&mapped.bdf).as_deref() != Some(crate::bind::VFIO) {
        return Err(SpdkAttachError::KernelBinding);
    }
    Ok(admitted)
}

/// A caller whose holder already attached the range's controller uses [`admit_lent`] for the admission checks
/// shared with [`admit_fresh`].
pub fn admit_lent(
    host: &Host,
    lock: &OwnerLock,
    metadata: &dyn Metadata,
    config: SpdkConfig,
    reach: crate::failover::records::Reach,
) -> Result<FreshAdmission, SpdkAttachError> {
    use crate::failover::admission::AdmissionError;
    if !config.is_valid() {
        return Err(SpdkAttachError::Config);
    }
    if reach == crate::storage::device::Reach::Shared {
        return Err(SpdkAttachError::Authority(AdmissionError::Binding));
    }
    let authority = lock
        .prepare_authority(host, metadata)
        .map_err(SpdkAttachError::Authority)?;
    let mapped = authority.mapped();
    super::disk::single_entry(mapped, reach)?;
    super::checks::recorded_identity(mapped).map_err(SpdkAttachError::Identity)?;
    if !super::checks::recorded_geometry(mapped) {
        return Err(SpdkAttachError::Authority(AdmissionError::Unattached));
    }
    Ok(FreshAdmission { authority, config })
}

pub enum LentStart<'b> {
    Fresh(FreshAdmission),
    Restart(LocalRecord, &'b crate::bind::NvmeBinding),
}

/// The caller passes a mapped and verified `registration`.
///
/// # Errors
///
/// Each error carries the driver, which the caller stops.
pub fn connect_lent<'l, N: Native>(
    leased: Leased<'l, N>,
    (host, lock, metadata): (&Host, &OwnerLock, &dyn Metadata),
    registration: &ArenaRegistration<'_>,
    start: LentStart<'_>,
    reach: crate::failover::records::Reach,
) -> SingleConnected<SpdkDisk<'l, N, Lent>> {
    use crate::failover::admission::AdmissionError;
    let other = || SpdkAttachError::Authority(AdmissionError::Binding);
    let admitted = match start {
        LentStart::Fresh(FreshAdmission { authority, .. }) => {
            let reread = lock.prepare_authority(host, metadata);
            let reread = reread.map_err(SpdkAttachError::Authority);
            reread.and_then(|reread| match reread.matches(&authority) {
                true => super::disk::single_entry(authority.mapped(), reach).map(|()| authority),
                false => Err(other()),
            })
        }
        LentStart::Restart(record, built) => {
            super::disk::restart_authority(host, lock, record, Some((reach, built)))
        }
    };
    let unready = |disk, refused| Err(ConnectError::Unready(disk, refused));
    let mut disk = match admitted {
        Ok(authority) => match leased.installed(authority) {
            Ok(disk) => disk,
            Err(disk) => return unready(disk, Unready::Install(other())),
        },
        Err(refused) => return unready(Box::new(leased.into_disk()), Unready::Install(refused)),
    };
    if !disk.reach_ready() {
        return Err(ConnectError::Controller(Box::new(disk)));
    }
    match disk.enable_reservations(registration) {
        Ok(()) => {
            let pair = disk.own();
            Ok((disk, pair, Compared(())))
        }
        Err(refused) => unready(Box::new(disk), Unready::Reservations(refused)),
    }
}

pub fn connect_single_fresh<'l, N: Native>(
    host: &Host,
    lock: &'l OwnerLock,
    metadata: &dyn Metadata,
    registration: &mut ArenaRegistration<'_>,
    admitted: FreshAdmission,
    reach: crate::storage::device::Reach,
    limits: ReservationLimits,
) -> SingleConnected<SpdkDisk<'l, N>> {
    let (authority, config) = admitted.opened();
    let disk = attach_or_hold(registration, |registration| {
        let admitted = (authority, reach);
        SpdkDisk::attach_single_fresh(host, lock, metadata, registration, config, admitted, limits)
    })
    .map_err(ConnectError::Attach)?;
    compared(readied(disk, registration))
}

/// [`admit_fresh`] for a range that this process's holder lends as `entry`. The holder's attach checked the device's
/// identity, geometry and kernel driver, so the admission holds the owner's record to that entry in every field.
///
/// # Errors
///
/// `SpdkAttachError::Config` for an invalid `config`; `SpdkAttachError::Authority` with the admission's refusal, and
/// with `AdmissionError::Binding` for a record of another entry than `entry`.
#[cfg(any(test, kestrike_lab))]
#[cfg_attr(
    not(any(test, feature = "measure")),
    expect(dead_code, reason = "the measuring program alone lends a range")
)]
pub(crate) fn admit_range(
    host: &Host,
    lock: &OwnerLock,
    metadata: &dyn Metadata,
    config: SpdkConfig,
    entry: &crate::bind::NvmeBinding,
) -> Result<FreshAdmission, SpdkAttachError> {
    use crate::failover::admission::AdmissionError;
    if !config.is_valid() {
        return Err(SpdkAttachError::Config);
    }
    let authority = lock.prepare_authority(host, metadata);
    let authority = authority.map_err(SpdkAttachError::Authority)?;
    match authority.mapped() == entry {
        true => Ok(FreshAdmission { authority, config }),
        false => Err(SpdkAttachError::Authority(AdmissionError::Binding)),
    }
}

/// The driver of a lent range as `lock`'s stored record names it, over a `registration` whose every page is verified.
/// `admitted` is the entry that the fencer admitted, and `seat` has to lend that entry.
///
/// # Errors
///
/// As [`connect_single_fresh`]. On [`ConnectError::Attach`] the seat is dropped, and its holder frees the range.
#[cfg(any(test, kestrike_lab))]
#[cfg_attr(
    not(any(test, feature = "measure")),
    expect(dead_code, reason = "the measuring program alone lends a range")
)]
pub(crate) fn connect_range<'l, N: Native>(
    host: &Host,
    lock: &'l OwnerLock,
    registration: &mut ArenaRegistration<'_>,
    admitted: &crate::bind::NvmeBinding,
    seat: super::Seat<N>,
) -> SingleConnected<SpdkDisk<'l, N, super::Lent>> {
    use crate::failover::admission::AdmissionError;
    let refused = |why| ConnectError::Attach(SpdkAttachError::Authority(why));
    if seat.entry() != admitted {
        return Err(refused(AdmissionError::Binding));
    }
    let record = crate::failover::restart::LocalSource::local(lock);
    let record = record.map_err(|_| refused(AdmissionError::Record))?;
    let disk = SpdkDisk::lent(seat, (host, lock), registration, record);
    let mut disk = disk.map_err(ConnectError::Attach)?;
    if !disk.reach_ready() {
        return Err(ConnectError::Controller(Box::new(disk)));
    }
    match disk.enable_reservations(registration) {
        Ok(()) => {
            let pair = disk.own();
            Ok((disk, pair, Compared(())))
        }
        Err(refused) => {
            let unready = Unready::Reservations(refused);
            Err(ConnectError::Unready(Box::new(disk), unready))
        }
    }
}

/// The fresh first acquisition's connect: [`SpdkDisk::attach`], which authenticates the assignment, reads the local
/// record the fresh path persisted under `lock` and confirms the instance and availability zone through `metadata`,
/// then [`ready`]. The fresh path calls it only after its acknowledged `E` bump.
///
/// The instance and zone confirmation is as strong as `metadata`. A production caller passes the instance metadata
/// service ([`Imds`](crate::bind::Imds)) and opens its session inside the connect closure, so the token covers both
/// requests after the bump. The fresh path's local records take no assignment, so a missing host key or an invalid assignment
/// refuses here, after the bump. The caller therefore authenticates the assignment, and checks its instance, mapped
/// volume and zone, before the sequence runs, and builds the local records' binding and key from it; this attach then
/// rechecks them.
///
/// Between the attach and [`ready`], [`SpdkDisk::ready`] must report the controller enabled and ready.
///
/// # Errors
///
/// `connect_fresh` returns [`ConnectError::Attach`] with the refusal when the attach fails.
/// [`ConnectError::Controller`] and [`ConnectError::Unready`] carry the attached driver.
pub fn connect_fresh<'l, N: Native>(
    host: &Host,
    lock: &'l OwnerLock,
    metadata: &dyn Metadata,
    registration: &mut ArenaRegistration<'_>,
    config: SpdkConfig,
    limits: ReservationLimits,
) -> Connected<SpdkDisk<'l, N>> {
    let disk = attach_or_hold(registration, |registration| {
        SpdkDisk::attach(host, lock, metadata, registration, config, limits)
    })
    .map_err(ConnectError::Attach)?;
    readied(disk, registration)
}

/// Runs `calls`, which attach a controller, hold one or stop one. An unwind out of them drops the driver with its
/// controller as it stands, and no register read of this process shows that controller disabled behind it. An
/// unwind that went on would end the process, which gives its pages back while the controller may still write
/// them. So [`hold`] parks the thread, with the panic payload still in scope, behind a notice that gives the
/// panic's text and says that the `name` unwound. The notice reaches the park as its parts, the name and the
/// panic's text as they stand, so the notice and its park ask the allocator for nothing, where a refused
/// allocation would end the process as the unwind would. The unwind itself is not held to that: it made its
/// payload ahead of the catch.
pub(crate) fn or_hold<T>(name: &str, calls: impl FnOnce() -> T) -> T {
    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(calls));
    ran.unwrap_or_else(|panic| {
        let cause = (panic.downcast_ref::<String>().map(String::as_str))
            .or_else(|| panic.downcast_ref::<&str>().copied())
            .unwrap_or("a panic that carries no text");
        hold(&format_args!(
            "{name}: {cause}\nkestrike: the {name} unwound with its controller's stop unproven"
        ))
    })
}

/// If `attach` fails with the device count of `registration` above its value before the call, [`hold`] parks the
/// thread and keeps `registration` alive for the attached controller. `attach` leases its device before it
/// configures the controller, and a failure must leave that lease counted only for a controller it left attached.
/// If `attach` unwinds, [`or_hold`] parks the thread. The notice of a kept controller reaches the park as its
/// parts, the refusal among them, so neither this function nor the park builds a text of it. The refusal writes
/// itself at each attempt, and what its `Display` asks for there is the refusal's own.
pub(crate) fn attach_or_hold<D>(
    registration: &mut ArenaRegistration<'_>,
    attach: impl FnOnce(&mut ArenaRegistration<'_>) -> Result<D, SpdkAttachError>,
) -> Result<D, SpdkAttachError> {
    let leased = registration.devices();
    let attached = or_hold("attach", || attach(registration));
    attached.inspect_err(|error| {
        if registration.devices() > leased {
            let kept = match registration.kept() {
                Some(Kept::Unproven) => " with its stop unproven",
                Some(Kept::Undetached) => " behind a refused detach",
                None => "",
            };
            hold(&format_args!(
                "attach: {error}\nkestrike: the refused attach kept the controller attached{kept}"
            ));
        }
    })
}

/// `Inspected` exposes the acceptance record and
/// [`Inspected::stop`] while the registration remains unmapped, so its holder submits only the attach's own admin
/// commands and the stop.
#[must_use]
pub(crate) struct Inspected<'l, N: Native>(SpdkDisk<'l, N>);

impl<'l, N: Native> Inspected<'l, N> {
    pub(super) fn new(disk: SpdkDisk<'l, N>) -> Self {
        Self(disk)
    }

    pub(crate) fn acceptance(&self) -> &DeviceAcceptance {
        self.0.acceptance()
    }

    /// # Errors
    ///
    /// As [`stop`].
    pub(crate) fn stop(
        self,
        mut registration: ArenaRegistration<'_>,
        patience: Duration,
        deadline: &Watchdog,
        arm: impl FnOnce() -> Result<Watchdog, String>,
    ) -> Result<Watchdog, String> {
        let mut disk = self.0;
        disabled(&mut disk, &mut registration, patience)?;
        admit(
            deadline,
            "the stop outlived its deadline at its proven disable",
        );
        let (watchdog, undone) = unregistered_within(registration, arm, || {
            admit(
                deadline,
                "the stop outlived its deadline inside its unregistration",
            );
        })?;
        admit(
            deadline,
            "the stop outlived its deadline at its unregistration",
        );
        detached(disk, &undone, watchdog)
    }

    #[cfg(test)]
    pub(crate) fn into_disk(self) -> SpdkDisk<'l, N> {
        self.0
    }
}

fn readied<'l, N: Native>(
    mut disk: SpdkDisk<'l, N>,
    registration: &mut ArenaRegistration<'_>,
) -> Connected<SpdkDisk<'l, N>> {
    if !disk.reach_ready() {
        return Err(ConnectError::Controller(Box::new(disk)));
    }
    match ready(registration, &mut disk) {
        Ok(()) => {
            let pair = disk.own();
            Ok((disk, pair))
        }
        Err(unready) => Err(ConnectError::Unready(Box::new(disk), unready)),
    }
}

/// Ends `disk` and `registration` through PROVEN-STOP and returns the armed watchdog, whose deadline also covers the
/// environment's finish. A controller disable still pending after `patience` parks the thread.
///
/// `registration` is the one `disk` leased, `disk` is its last live lease, and nothing has taken `disk`'s stop proof;
/// otherwise the stop parks or refuses.
///
/// # Errors
///
/// A device-stopped record, watchdog, unregistration or detach that failed. Every error follows the proven disable,
/// and consumes both handles: the controller stays attached, and a refused unregistration keeps the arena
/// registered for the process's life.
pub fn stop<N: Native>(
    mut disk: SpdkDisk<'_, N>,
    mut registration: ArenaRegistration<'_>,
    patience: Duration,
) -> Result<Watchdog, String> {
    disabled(&mut disk, &mut registration, patience)?;
    let (watchdog, undone) = unregistered(registration, teardown_watchdog)?;
    detached(disk, &undone, watchdog)
}

/// If `quiesce()` returns `Stopped` after `patience` elapses, `disabled` still calls `disk.stop_proof()`.
fn disabled<N: Native>(
    disk: &mut SpdkDisk<'_, N>,
    registration: &mut ArenaRegistration<'_>,
    patience: Duration,
) -> Result<(), String> {
    let stopped = match proven(disk, patience) {
        Ok(stopped) => stopped,
        Err(StopUnproven::Disable) => hold("the controller's stop stayed unproven"),
        Err(StopUnproven::Proof) => hold("the controller gave no stop proof"),
    };
    registration
        .device_stopped(stopped)
        .map_err(|error| format!("device stopped: {error:?}"))
}

/// Why [`proven`] returned no stop proof.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StopUnproven {
    /// A quiesce was still short of `Stopped` after the patience.
    Disable,
    /// The stopped driver holds no stop proof: an earlier stop took it.
    Proof,
}

/// Quiesces `disk` until it reports `Stopped` and takes its stop proof. It parks nothing: a caller that must not
/// return behind an unproven stop holds on the error, as [`stop`] does. A quiesce that returns `Stopped` after
/// `patience` elapsed still gives the proof.
///
/// # Errors
///
/// `Disable` when a quiesce was still short of `Stopped` after `patience`, and `Proof` when the stopped driver
/// gave no proof. The controller then stays attached, and enabled where its disable is unproven.
pub(super) fn proven<N: Native>(
    disk: &mut SpdkDisk<'_, N>,
    patience: Duration,
) -> Result<crate::native::DeviceStopped, StopUnproven> {
    let stopping = Instant::now();
    while disk.quiesce() != QuiesceStatus::Stopped {
        #[cfg(test)]
        if STOP_EXPIRED.take() {
            return Err(StopUnproven::Disable);
        }
        if stopping.elapsed() > patience {
            return Err(StopUnproven::Disable);
        }
    }
    disk.stop_proof().ok_or(StopUnproven::Proof)
}

/// On a refused detach, `detached` calls [`Watchdog::disarm`] and retains the driver through `drop(watchdog)`.
fn detached<N: Native>(
    disk: SpdkDisk<'_, N>,
    undone: &Unregistered<'_>,
    watchdog: Watchdog,
) -> Result<Watchdog, String> {
    match disk.detach(undone) {
        Ok(()) => Ok(watchdog),
        Err(refused) => {
            let _ = watchdog.disarm();
            drop(watchdog);
            drop(refused);
            Err("the controller stayed attached".to_owned())
        }
    }
}

/// `unregistered` unregisters `registration` under the watchdog returned by `arm`.
///
/// # Errors
///
/// `unregistered` propagates `arm` errors unchanged and prefixes unregistration errors with `unregister: `.
pub(crate) fn unregistered<'a>(
    registration: ArenaRegistration<'a>,
    arm: impl FnOnce() -> Result<Watchdog, String>,
) -> Result<(Watchdog, Unregistered<'a>), String> {
    unregistered_within(registration, arm, || {})
}

/// Before each native teardown call, `undo` runs `gate` and then checks `watchdog.due()`. If `gate` parks the caller, the caller retains `registration` while parked.
fn unregistered_within<'a>(
    registration: ArenaRegistration<'a>,
    arm: impl FnOnce() -> Result<Watchdog, String>,
    gate: impl Fn(),
) -> Result<(Watchdog, Unregistered<'a>), String> {
    let watchdog = arm()?;
    match registration.unregister_within(&watchdog, gate) {
        Ok(undone) => Ok((watchdog, undone)),
        Err(retained) => {
            let _ = watchdog.disarm();
            drop(watchdog);
            let error = format!("unregister: {:?}", retained.error);
            drop(retained);
            Err(error)
        }
    }
}

pub(crate) const TEARDOWN: Duration = Duration::from_secs(30);

pub(crate) const TEARDOWN_EXPIRED: &str = "the teardown watchdog expired";

fn unstarted(error: std::io::Error) -> String {
    format!("watchdog: {error}")
}

/// When the watchdog misses its deadline, [`Park`] parks the watchdog worker indefinitely, so the owner thread waits
/// indefinitely when it drops the watchdog.
pub(crate) fn teardown_watchdog() -> Result<Watchdog, String> {
    parking_watchdog(TEARDOWN, TEARDOWN_EXPIRED)
}

/// Arms a watchdog of `deadline` over [`Park`], which parks the watchdog's worker behind the notice `expired` when
/// the deadline is missed.
///
/// # Errors
///
/// The OS error of a watchdog thread that cannot start, as text.
pub(crate) fn parking_watchdog(
    deadline: Duration,
    expired: &'static str,
) -> Result<Watchdog, String> {
    Watchdog::arm(deadline, Arc::new(Park(expired))).map_err(unstarted)
}

pub(crate) fn parking_reserved(
    deadline: Duration,
    expired: &'static str,
) -> Result<Reserved, String> {
    Watchdog::reserve(deadline, Arc::new(Park(expired))).map_err(unstarted)
}

/// Ends a fencer's table that still owns a command through PROVEN-STOP: quiesces it until every command of the table
/// ended, then ends its driver through [`stop`] with the patience left. A quiesce still unproven
/// after `patience` parks the thread with the table, its buffers and `registration` held, since a command the
/// controller still owns may write its buffer.
///
/// # Errors
///
/// As [`stop`].
pub fn stop_table<N: Native>(
    mut table: CommandTable<'_, SpdkDisk<'_, N>>,
    registration: ArenaRegistration<'_>,
    patience: Duration,
) -> Result<Watchdog, String> {
    let stopping = Instant::now();
    let mut out = Vec::with_capacity(usize::from(table.report().depth));
    while !matches!(table.quiesce(&mut out), QuiesceProgress::Quiesced(_)) {
        out.clear();
        if stopping.elapsed() > patience {
            hold("the fencer's table stayed unquiesced");
        }
    }
    out.clear();
    let Ok(disk) = table.release_idle() else {
        hold("the fencer's quiesced table still owned a command")
    };
    stop(
        disk,
        registration,
        patience.saturating_sub(stopping.elapsed()),
    )
}

/// The supervisor of a teardown's or a native phase's watchdog: on a missed deadline it parks the watchdog's thread
/// behind its notice, so the owner thread that drops the watchdog waits on it for good.
struct Park(&'static str);

impl Supervisor for Park {
    fn contain(&self) {
        hold(self.0);
    }
}

/// `deadline` is the attach phase's watchdog.
pub(crate) struct Within<'a> {
    pub(crate) deadline: &'a Watchdog,
    pub(crate) claim: &'a mut Option<DeviceLock>,
}

/// `admit` parks the calling thread when `deadline` has expired.
pub(crate) fn admit(deadline: &Watchdog, late: &str) {
    if deadline.due() {
        hold(late);
    }
}

pub(super) fn admit_within(deadline: Option<&Watchdog>, late: &str) {
    if let Some(deadline) = deadline {
        admit(deadline, late);
    }
}

/// The signal set that holds `signal` alone.
pub(crate) fn only(signal: libc::c_int) -> libc::sigset_t {
    // SAFETY: all-zero bytes are a valid `sigset_t`, which `sigemptyset` empties and `sigaddset`
    // extends by `signal`; an invalid `signal` leaves the set empty.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, signal);
        set
    }
}

/// Whether a park set the terminal's signals ignored for good. Who installs or restores the action of SIGINT or SIGHUP
/// holds the lock over it, and leaves the action as it is while the value is `true`.
static PARKED: Mutex<bool> = Mutex::new(false);

/// Locks [`PARKED`]. A caller that installs or restores the action of SIGINT or SIGHUP holds the returned lock across
/// the change, and makes none while the value is `true`.
pub(crate) fn signals_ignored() -> MutexGuard<'static, bool> {
    PARKED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Sets SIGINT, SIGHUP and SIGQUIT ignored for the process, ahead of a park. SIGINT and SIGHUP stay so, since each caller
/// of [`signals_ignored`] leaves their actions alone behind it.
pub(crate) fn ignore_terminal_signals() {
    let mut parked = signals_ignored();
    *parked = true;
    for signal in [libc::SIGINT, libc::SIGHUP, libc::SIGQUIT] {
        // SAFETY: `SIG_IGN` selects the kernel's ignore disposition, and the call changes the disposition
        // of `signal` alone.
        unsafe { libc::signal(signal, libc::SIG_IGN) };
    }
}

/// `file_size_signal_blocked` returns `true` if the call to block `SIGXFSZ` on the calling thread succeeds. While
/// the calling thread blocks `SIGXFSZ`, `write` fails with `EFBIG` if the soft file size limit prevents it from
/// writing even one byte. The block stays on the thread behind the call: the kernel leaves the signal of a refused
/// write pending on the thread, and an unblock would deliver it.
pub(crate) fn file_size_signal_blocked() -> bool {
    let signal = only(libc::SIGXFSZ);
    // SAFETY: `signal` is an initialized set, a null old mask is valid, and `pthread_sigmask` changes the mask of
    // the calling thread alone.
    unsafe { libc::pthread_sigmask(libc::SIG_BLOCK, &signal, std::ptr::null_mut()) == 0 }
}

/// A case's hook at its thread's park, which takes the notice's text. The text of a notice of parts is built for
/// it ([`told`]), so a case that refuses memory up to its park and parks on a notice of parts sets no hook.
#[cfg(test)]
type Held = Box<dyn FnOnce(&str)>;

/// A hook of the cases on the calling thread: a slot that holds the hook, and a flag that says whether the
/// thread holds one. The slot has a destructor, which the standard library registers through the C library at
/// the thread's first use of the slot, in a block of the C library's allocator, where a refusal ends the
/// process. The flag is const-initialized and has no destructor, so its use asks for nothing. A park looks at
/// the flag and uses the slot only behind it, so a thread that set no hook reaches its notice and its wait with
/// the slot unused.
#[cfg(test)]
pub(crate) struct Hook<T: 'static> {
    set: &'static std::thread::LocalKey<std::cell::Cell<bool>>,
    slot: &'static std::thread::LocalKey<std::cell::RefCell<Option<T>>>,
}

#[cfg(test)]
impl<T> Hook<T> {
    /// Gives the calling thread `hook` in the place of the one it held, or with `None` leaves it with none. A
    /// thread that holds no hook and is given none leaves the slot unused.
    pub(crate) fn set(&self, hook: Option<T>) {
        if self.set.replace(hook.is_some()) || hook.is_some() {
            self.slot.set(hook);
        }
    }

    /// Takes the calling thread's hook, which leaves the thread with none. A thread that holds no hook leaves
    /// the slot unused.
    pub(crate) fn take(&self) -> Option<T> {
        self.set.replace(false).then(|| self.slot.take()).flatten()
    }
}

static AHEAD_OF_A_PARK: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

pub(crate) fn ahead_of_a_park(lines: Option<String>) -> Option<String> {
    let mut ahead = AHEAD_OF_A_PARK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    std::mem::replace(&mut *ahead, lines)
}

#[cfg(test)]
thread_local! {
    static HELD_SET: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static HELD_SLOT: std::cell::RefCell<Option<Held>> = const { std::cell::RefCell::new(None) };
    /// Whether this thread's next look at a stop that is still pending finds its patience at an end.
    pub(crate) static STOP_EXPIRED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The hook a case sets for its thread's park: the park takes it ahead of its next wait and hands it the
/// notice's text.
#[cfg(test)]
pub(crate) static HELD: Hook<Held> = Hook {
    set: &HELD_SET,
    slot: &HELD_SLOT,
};

const ENDS: &str = "kestrike: SIGKILL, another fatal signal or a unit's stop timeout ends this custody, and none of them proves the device contained";

/// A case's stand-ins for a park of its own thread: the lines written ahead of the first notice, in the place
/// of the lines a caller left for the park, the stream that each attempt at the notice is given, in the place of
/// standard error, and the wait of the park's loop, in the place of the thread's own. A park over them makes no
/// mask call, sets no signal ignored, takes no line a caller left and leaves `HELD` as it stands.
#[cfg(test)]
pub(super) type ScriptedPark = (
    Option<String>,
    Box<dyn FnMut() -> Option<Box<dyn Write>>>,
    Box<dyn FnMut(Option<Duration>)>,
);

#[cfg(test)]
thread_local! {
    static SCRIPTED_PARK_SET: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static SCRIPTED_PARK_SLOT: std::cell::RefCell<Option<ScriptedPark>> = const { std::cell::RefCell::new(None) };
}

/// The stand-ins a case sets for the next park of its thread, which takes them at its call.
#[cfg(test)]
pub(super) static SCRIPTED_PARK: Hook<ScriptedPark> = Hook {
    set: &SCRIPTED_PARK_SET,
    slot: &SCRIPTED_PARK_SLOT,
};

/// How long a park of the storage side waits between two attempts at its notice: a working value.
const NOTICE_PERIOD: Duration = Duration::from_secs(60);

/// The park of the storage side: the connects, the stops, their watchdogs and the soak, and in a test build the
/// network hardware runner (`stopped_or_held` in `crates/kestrike/src/net/ena_hardware_tests.rs`), the hardware
/// cases and the cases that read a park. It parks the calling
/// thread for good and attempts its notice on standard error at once and again behind each [`NOTICE_PERIOD`], for
/// as long as the process lives, so an attempt that standard error refused is followed by another. Where the host
/// refuses the thread's timed wait, the thread keeps its custody and makes no later attempt until its park
/// returns. [`parked`]
/// states what every park does.
pub(crate) fn hold(why: &(impl Display + ?Sized)) -> ! {
    parked(why, Some(NOTICE_PERIOD))
}

/// The park of the hosted client, whose contract with the program that embeds it states one attempt at its
/// notice:
/// it parks the calling thread for good behind one attempt at its notice and makes none later, and its every
/// wait is [`waited`], which asks for no thread handle. [`parked`] states
/// what every park does.
pub(crate) fn hold_once(why: &(impl Display + ?Sized)) -> ! {
    parked(why, None)
}

/// The lock, the word and the condition of [`waited`]. The word is false but where a case of the connect module
/// sets it to return one wait; no other code sets it or signals the condition.
pub(super) static WAIT: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());

/// Waits on the condition of [`WAIT`], under its lock, until the word is set, and sets the word false again as
/// it returns, so one setting returns one wait. [`parked`] states why a park waits here and what the wait asks
/// of its thread.
fn waited() {
    let (lock, condition) = &WAIT;
    let mut word = lock.lock().unwrap_or_else(PoisonError::into_inner);
    while !*word {
        word = condition.wait(word).unwrap_or_else(PoisonError::into_inner);
    }
    *word = false;
}

/// When `blocked` is true and `AHEAD_OF_A_PARK.try_lock()` succeeds, the thread takes any pending lines and
/// attempts to write them before its first notice. The lines get that one attempt: where standard error refuses
/// it they are dropped, and a later attempt writes the notice alone.
///
/// Parks the calling thread for good. It attempts a notice on standard error at once and, under a `period`, again
/// behind each wait of that period; with no period it makes that one attempt alone. A notice is two lines, the
/// line of `why` and [`ENDS`]. `why` is a text, or the parts of one as `format_args!` makes them: each attempt
/// writes it into the stream part by part and the park builds no text of it, so the park asks the allocator for
/// nothing, and a notice for what the `Display` of its parts asks for. Standard error holds no buffer, so the
/// notice of a text reaches it in five parts as well, under the stream's one lock: a process that is killed
/// between two parts leaves a cut line, and a notice of parts has more places for that cut. The thread first
/// blocks `SIGXFSZ`, `SIGPIPE` and `SIGTTOU` on itself, by one mask call: a notice written past the file size
/// limit, or into a pipe or a socket that nobody reads under a host that keeps the default action of `SIGPIPE`,
/// would end the process and the custody with it, and a notice written from a background group to a terminal
/// that stops such writers would stop the process. It then sets the terminal's signals ignored for the process.
/// The block stays on the thread, which parks for good, so a signal that a
/// refused write leaves pending is never delivered. A thread whose mask call fails skips every notice. A notice
/// standard error
/// refuses is dropped: an unwind out of here would end the process with the custody the park exists to keep.
///
/// Under a period the thread waits in [`crate::bind::timed_wait`], on no path through the standard library's
/// sleep, which panics on an error answer of its system call, as a host's system call policy can give one. That
/// wait reads a failed call, a malformed result among them, as a value and builds no text of it, so it asks the
/// allocator for nothing where a refused allocation would end the process. Where that
/// wait answers an error the thread waits in [`waited`], as a park with no period does, so a refused
/// wait is followed by no attempt until that wait returns. [`waited`] waits on the condition of [`WAIT`] under
/// its lock until the word of [`WAIT`] is set, which no code outside the cases does. A wait on the condition
/// that returns with the word unset is followed by another, so a host that refuses that wait's system call as
/// well keeps the thread inside [`waited`], where a return to the park's loop would write notices with no wait
/// between them. The thread waits there and not in `std::thread::park`, which asks for the
/// calling thread's handle: a thread that the standard library did not spawn, and that asked for no handle
/// before, has none, and the library then makes one out of the system allocator, where a refused allocation
/// ends the process with the custody the park exists to keep. The lock and the condition belong to no thread
/// and take, on Linux, no memory but the static's own, where the library waits on them, so the wait asks for no
/// handle and allocates nothing, whichever runtime started the thread. It does not unwind either: a poisoned
/// lock is taken as it stands, at the lock and behind each wait, and the library's wait states a panic only for
/// a condition waited on under more than one lock, which this one never is.
fn parked(why: &(impl Display + ?Sized), period: Option<Duration>) -> ! {
    #[cfg(test)]
    if let Some((ahead, open, wait)) = SCRIPTED_PARK.take() {
        noticed(why, period, ahead, open, wait)
    }
    let blocked = write_signals_blocked();
    ignore_terminal_signals();
    let ahead = if blocked {
        (AHEAD_OF_A_PARK.try_lock().ok()).and_then(|mut ahead| ahead.take())
    } else {
        None
    };
    noticed(
        why,
        period,
        ahead,
        || blocked.then(|| std::io::stderr().lock()),
        |period| {
            #[cfg(test)]
            if let Some(held) = HELD.take() {
                told(held, &why);
            }
            if period.is_none_or(|period| crate::bind::timed_wait(period).is_err()) {
                waited();
            }
        },
    )
}

/// Hands a case's hook the text of the notice `why`. A notice that its `Display` writes as one part is a text
/// already and reaches the hook as it stands: a case that refuses memory up to its park lifts the refusal
/// inside its hook, so no text is built ahead of the hook for it. The text of a notice of several parts is built
/// here, in a test build alone and for a case that set the hook.
#[cfg(test)]
fn told(held: Held, why: &dyn Display) {
    struct Parts(usize);

    impl std::fmt::Write for Parts {
        fn write_str(&mut self, _: &str) -> std::fmt::Result {
            self.0 += 1;
            Ok(())
        }
    }

    struct Whole(Option<Held>);

    impl std::fmt::Write for Whole {
        fn write_str(&mut self, text: &str) -> std::fmt::Result {
            if let Some(held) = self.0.take() {
                held(text);
            }
            Ok(())
        }
    }

    let mut parts = Parts(0);
    let _ = std::fmt::write(&mut parts, format_args!("{why}"));
    if parts.0 == 1 {
        let _ = std::fmt::write(&mut Whole(Some(held)), format_args!("{why}"));
    } else {
        held(&why.to_string());
    }
}

/// The park's loop over its stream and its wait: an attempt at the notice of `why` at once and, under a `period`,
/// again behind each `wait` of that period; with no period, `wait` for good behind the one attempt. Each attempt
/// writes to the stream `open` gives for it, and `open` gives no stream where the thread must not write. The
/// first attempt that has a stream writes `ahead`, the lines left for the park, ahead of its notice, and no
/// later attempt writes them. A write the stream refuses is dropped, and the loop itself neither returns nor
/// unwinds. The loop makes its next attempt behind each return of `wait`, so a `wait` whose timed wait fails
/// holds the thread otherwise and neither unwinds nor returns at once: an unwind would end the park, and a
/// return at once would write notices with no wait between them.
fn noticed<W: Write>(
    why: &(impl Display + ?Sized),
    period: Option<Duration>,
    mut ahead: Option<String>,
    mut open: impl FnMut() -> Option<W>,
    mut wait: impl FnMut(Option<Duration>),
) -> ! {
    let mut attempt = || {
        if let Some(mut stream) = open() {
            if let Some(lines) = ahead.take() {
                let _ = writeln!(stream, "{lines}");
            }
            let _ = writeln!(
                stream,
                "kestrike: {why}; custody stays held until the host is contained\n{ENDS}"
            );
        }
    };
    attempt();
    loop {
        wait(period);
        if period.is_some() {
            attempt();
        }
    }
}
