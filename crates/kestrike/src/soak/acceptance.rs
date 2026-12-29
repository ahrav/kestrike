//! The device acceptance mode of `kestrike-soak`, which prints the bound device's acceptance record or attach refusal.
//!
//! The mode's attach and its stop each run under a watchdog deadline of [`PHASE`], and its teardown under the
//! teardown watchdog. The mode returns a judgment only where each of the three ended inside its deadline. A native
//! call that has not returned when its deadline passes, and a phase that returns past it, end in the watchdog
//! supervisor's containment, which parks the process with the custody it still holds.
//!
//! The mode holds its DMA policy to the host's posture behind its device claim and ahead of its arena
//! ([`posture_admitted`]). Where the registration's rule admits neither address mode for what the host shows under
//! the policy, the mode ends there with an error that names the policy and the reading and gives the cause and the
//! remedy in the words of the registration's mode refusal. The same check holds
//! FRAME-HELD to that reading: under a policy that allows a host with no IOMMU, a host whose kernel may move a
//! huge page ends there on the registration's own line for it. A mode that ends at the check has built no arena,
//! and the environment is not initialized with the volume's address. The registration keeps its own check of the
//! address mode the environment chose.

use std::fmt::Display;
use std::os::fd::AsFd;
use std::path::Path;
use std::time::Duration;

use super::SMOKE;
use super::bound::{
    Recorded, SPDK, core_below, inspection_arena, owner_lock, posture_admitted, recorded,
    registration_refusal, release, started_within, startup_notice, torn_down,
};
use super::held::{POOL, Start, Unadmitted, admitted};
use super::inputs::{Given, InForce};
use super::output::{Sink, Threaded, sink};
use crate::bind::{DeviceLock, Host, NvmeBinding, OwnerLock, format_pci};
use crate::native::{
    ArenaRegistration, Disarm, DmaObserved, DmaPolicy, EnvConfig, Environment, NativeDma, Reserved,
    Watchdog, pci_address, write_signals_blocked,
};
use crate::net::serving::Serving;
use crate::storage::device::connect::{
    Inspected, TEARDOWN, TEARDOWN_EXPIRED, Within, attach_or_hold, parking_reserved,
    teardown_watchdog, unregistered,
};
use crate::storage::device::{DeviceClaim, Spdk};
use crate::storage::{
    DeviceAcceptance, LinuxPlatform, Named, Native, OpenReport, Provenance, ReservationLimits,
    SpdkAttachError, SpdkDisk, Unreported,
};

/// `Accepted` means the driver attached and every supply verdict of its record is accepted. `Refused` covers both an
/// attach refusal and an attached driver whose record refuses a supply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Judged {
    Accepted,
    Refused,
}

impl Judged {
    /// `status` returns the process exit code.
    pub fn status(self) -> u8 {
        match self {
            Self::Accepted => 0,
            Self::Refused => 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unjudged {
    Error(String),
    Undelivered(String),
    Held(String),
}

impl Unjudged {
    pub fn status(&self) -> u8 {
        match self {
            Self::Error(_) => 2,
            Self::Undelivered(_) => 3,
            Self::Held(_) => 1,
        }
    }

    fn behind(self, cleanup: Result<(), String>) -> Self {
        match self {
            Self::Error(error) => Self::Error(behind(error, cleanup)),
            Self::Undelivered(error) => Self::Undelivered(behind(error, cleanup)),
            Self::Held(error) => Self::Held(behind(error, cleanup)),
        }
    }
}

impl From<String> for Unjudged {
    fn from(error: String) -> Self {
        Self::Error(error)
    }
}

impl From<&str> for Unjudged {
    fn from(error: &str) -> Self {
        Self::Error(error.to_owned())
    }
}

pub fn exit_status(outcome: Result<Judged, Unjudged>) -> (u8, Option<String>) {
    match outcome {
        Ok(judged) => (judged.status(), None),
        Err(unjudged) => {
            let (Unjudged::Error(error) | Unjudged::Undelivered(error) | Unjudged::Held(error)) =
                &unjudged;
            (unjudged.status(), Some(format!("kestrike-soak: {error}")))
        }
    }
}

/// [`concluded`] returns `judged` only when `printed` and teardown both succeed.
pub(super) struct Stepped {
    pub(super) judged: Judged,
    pub(super) watchdog: Watchdog,
    pub(super) printed: Result<(), Unjudged>,
}

pub(super) const CHANGED: &str =
    "mappings: the connect read another instance, boot or binding than the checked read";

pub(super) const UNREAD: &str = "mappings: the connect read no mappings record";

pub(super) const STOPPED: &str = "the acceptance mode stopped before it printed a record";

fn stopped() -> Unjudged {
    format!("{}: {STOPPED}", Serving::asked()).into()
}

pub(super) const UNBLOCKED: &str = "SIGXFSZ, SIGPIPE and SIGTTOU: the acceptance mode could not block the signals on its owner thread";

/// Attach and stop each start a separate `PHASE` deadline.
pub(super) const PHASE: Duration = SMOKE.patience;

/// The reservation share allows two registrants and two commands.
pub(super) fn limits() -> Result<ReservationLimits, String> {
    ReservationLimits::new(2, 2, 10, 10).map_err(|error| format!("reservation limits: {error:?}"))
}

pub(super) fn behind(error: String, cleanup: Result<(), String>) -> String {
    match cleanup {
        Ok(()) => error,
        Err(failure) => format!("{error}; {failure}"),
    }
}

/// After `limits_as_errors` succeeds, a write that must extend a file beyond the process's file size limit returns
/// `EFBIG` because the process ignores `SIGXFSZ`.
pub fn limits_as_errors() -> std::io::Result<()> {
    // SAFETY: `SIG_IGN` selects the kernel's ignore disposition, and the call changes the disposition of `SIGXFSZ`
    // alone.
    match unsafe { libc::signal(libc::SIGXFSZ, libc::SIG_IGN) } {
        libc::SIG_ERR => Err(std::io::Error::last_os_error()),
        _ => Ok(()),
    }
}

/// `Ok(true)` means `setrlimit` set both `RLIMIT_CORE` limits to 1 byte. `Ok(false)` means the kernel refused
/// the call under a hard limit of zero, so both limits stay zero.
///
/// # Errors
///
/// `core_bounded` returns the original `setrlimit` error if `getrlimit` fails or reports a nonzero hard limit.
pub fn core_bounded() -> std::io::Result<bool> {
    let bound = libc::rlimit {
        rlim_cur: 1,
        rlim_max: 1,
    };
    // SAFETY: `setrlimit` reads `bound`, which lives on this stack through the call.
    if unsafe { libc::setrlimit(libc::RLIMIT_CORE, &raw const bound) } == 0 {
        return Ok(true);
    }
    let refused = std::io::Error::last_os_error();
    let mut held = bound;
    // SAFETY: `getrlimit` writes `held`, which lives on this stack through the call.
    match unsafe { libc::getrlimit(libc::RLIMIT_CORE, &raw mut held) } {
        0 if held.rlim_max == 0 => Ok(false),
        _ => Err(refused),
    }
}

/// A zero `RLIMIT_CORE` suppresses file-based core dumps. If the host's core pattern specifies a pipe, the
/// kernel sends the core dump to the collector (core(5)).
pub const CORE_AT_ZERO: &str = "the hard limit of 0 bytes stays, since this process may not raise it: where the core pattern pipes to a collector, the kernel still hands it this process's memory";

#[derive(Debug, PartialEq, Eq)]
pub enum Selected<T> {
    Ran(T),
    /// `Version` takes precedence over `Help`, `FormatSet` and `Refused`.
    Version,
    /// `Help` requires `words` to contain exactly `--help` or `-h` as its sole element.
    Help,
    Clock,
    /// `FormatSet` requires `words` to contain exactly `format-set` as its sole element.
    FormatSet,
    /// `Refused` stores a lossy string conversion of the second word if the first is `--help`, `-h`,
    /// `clock-reading` or `format-set`, and of the first word otherwise.
    Refused(String),
}

/// `selected` calls `limits_as_errors` before it reads `words`, and calls `selector`, and then `soak` or
/// `acceptance`, only when `words` is empty: a command line that holds a word reads no selector and starts no
/// mode.
pub fn selected<T>(
    words: impl IntoIterator<Item = std::ffi::OsString>,
    selector: impl FnOnce() -> Option<std::ffi::OsString>,
    soak: impl FnOnce() -> T,
    acceptance: impl FnOnce(&std::ffi::OsStr) -> T,
) -> std::io::Result<Selected<T>> {
    selected_behind(limits_as_errors, words, selector, soak, acceptance)
}

/// `selected_behind` returns the error of `install` before it reads `words`.
pub(super) fn selected_behind<T>(
    install: impl FnOnce() -> std::io::Result<()>,
    words: impl IntoIterator<Item = std::ffi::OsString>,
    selector: impl FnOnce() -> Option<std::ffi::OsString>,
    soak: impl FnOnce() -> T,
    acceptance: impl FnOnce(&std::ffi::OsStr) -> T,
) -> std::io::Result<Selected<T>> {
    install()?;
    let words: Vec<std::ffi::OsString> = words.into_iter().collect();
    if crate::version::asked(&words) {
        return Ok(Selected::Version);
    }
    let mut words = words.into_iter();
    let Some(first) = words.next() else {
        return Ok(Selected::Ran(match selector() {
            None => soak(),
            Some(selector) => acceptance(&selector),
        }));
    };
    let word = if first == "--help" || first == "-h" {
        Some(Selected::Help)
    } else if first == "clock-reading" {
        Some(Selected::Clock)
    } else if first == "format-set" {
        Some(Selected::FormatSet)
    } else {
        None
    };
    Ok(match (word, words.next()) {
        (Some(word), None) => word,
        (Some(_), Some(second)) => Selected::Refused(second.to_string_lossy().into_owned()),
        (None, _) => Selected::Refused(first.to_string_lossy().into_owned()),
    })
}

/// `helped` returns `(0, None)` when `output` and `printed` both succeed, and [`exit_status`] of their error
/// otherwise.
pub fn helped(text: &str) -> (u8, Option<String>) {
    match output().and_then(|mut out| printed(&mut out, &text)) {
        Ok(()) => (0, None),
        Err(undelivered) => exit_status(Err(undelivered)),
    }
}

pub(super) fn output() -> Result<Threaded, Unjudged> {
    sink(std::io::stdout().as_fd(), SMOKE.patience)
        .map_err(|error| Unjudged::Undelivered(format!("standard output: {error}")))
}

pub(super) fn ordered<L: std::borrow::Borrow<OwnerLock>>(
    host: &Host,
    allow_no_iommu: Given<bool>,
    locked: impl FnOnce() -> Result<L, String>,
    open: impl FnOnce(&OwnerLock, Provenance<'_>, Named<'_>, &mut dyn Sink) -> Result<Judged, Unjudged>,
) -> Result<Judged, Unjudged> {
    let mut out = output()?;
    let lock = locked()?;
    let lock = lock.borrow();
    let Recorded {
        instance,
        boot,
        nvme,
        mark,
    } = recorded(host, lock)?;
    let device = Named::of(&nvme).map_err(|error| format!("mappings: {error:?}"))?;
    let device = device.marked(mark);
    let provenance = Provenance {
        instance: &instance,
        boot: &boot,
    };
    let _serving =
        Serving::try_installed().map_err(|error| format!("the stop signals: {error}"))?;
    let taken = InForce::acceptance(allow_no_iommu);
    startup_notice(format_args!("kestrike-soak: {taken}"));
    open(lock, provenance, device, &mut out)
}

pub fn device_acceptance(mappings: &Path, allow_no_iommu: Given<bool>) -> Result<Judged, Unjudged> {
    if !write_signals_blocked() {
        return Err(UNBLOCKED.into());
    }
    let host = Host::system();
    ordered(
        &host,
        allow_no_iommu,
        || owner_lock(mappings),
        |lock, provenance, device, out| {
            let observed = || DmaObserved::read(&NativeDma);
            opened(
                &host,
                lock,
                provenance,
                device,
                allow_no_iommu.value,
                observed,
                out,
            )
        },
    )
}

/// Takes the device claim of `device`'s entry ahead of the step's environment, whose initialization is given the
/// entry's address: under the device lock the PCI pair the host reads at that address reads as the recorded
/// pair, and the step's attach then connects under the same lock. A refused claim is the step's refusal, printed
/// as a refused attach is: a device that took the recorded address, or a lock held elsewhere, ends the step with
/// no environment initialized.
///
/// # Errors
///
/// The step's end behind a refused claim: `Judged::Refused` once the refusal is printed, or the print's failure.
pub(super) fn claimed(
    host: &Host,
    provenance: Provenance<'_>,
    device: Named<'_>,
    out: &mut dyn Sink,
) -> Result<DeviceClaim, Result<Judged, Unjudged>> {
    DeviceClaim::acquire_marked(host, device.entry(), device.mark()).map_err(|error| {
        let (judged, printed) = reported(out, provenance, device, Err(&error));
        printed.map(|()| judged)
    })
}

pub(super) fn environment<T, E: std::fmt::Debug>(
    initialize: impl FnOnce(&mut String) -> Result<T, E>,
) -> Result<T, String> {
    started_within(std::io::stderr().as_fd(), SMOKE.patience, initialize)
        .map_err(|error| format!("environment: {error:?}"))
}

/// The mode's step over the bound device: the device claim, the environment, the registration, the attach
/// with its print and its stop ([`step`]), then the environment's finish and the arena's release.
///
/// THE FINISH FOLLOWS NO OPEN FUNCTION, which is the caller's duty at [`Environment::finish`]: the environment is
/// allowed one function, the volume's controller. Its native initialization starts the EAL, whose bus probe maps
/// a function only for a driver that is registered with the bus by then, and registers the NVMe driver with the
/// bus behind that probe (`rte_eal_init` ahead of `pci_env_init` in `spdk_env_init` of the pinned install). The
/// probe that maps the controller and turns its bus mastering on runs in the driver's own enumeration, which the
/// step's attach starts, over the registration ([`attach`]). So where the registration refused, no call of this
/// process has opened the controller, and the finish there follows no stop. Behind a registration the finish
/// stands behind that registration's undo, which refuses while a leased device has not proved its stop, and
/// each error of the step skips the finish and the release.
pub(super) fn opened(
    host: &Host,
    lock: &OwnerLock,
    provenance: Provenance<'_>,
    device: Named<'_>,
    allow_no_iommu: bool,
    observed: impl FnOnce() -> DmaObserved,
    out: &mut dyn Sink,
) -> Result<Judged, Unjudged> {
    let claim = match claimed(host, provenance, device, out) {
        Ok(claim) => claim,
        Err(ended) => return ended,
    };
    let mut start = None;
    let judged = inspected(
        host,
        lock,
        provenance,
        (device, claim),
        (allow_no_iommu, observed),
        out,
        &mut start,
    );
    let ended = start.as_mut().map_or(Ok(()), Start::ended);
    match (judged, ended) {
        (judged, Ok(())) => judged,
        (Ok(_), Err(error)) => Err(error.into()),
        (Err(unjudged), Err(error)) => Err(unjudged.behind(Err(error))),
    }
}

fn inspected<'l>(
    host: &Host,
    lock: &'l OwnerLock,
    provenance: Provenance<'_>,
    (device, claim): (Named<'_>, DeviceClaim),
    (allow_no_iommu, observed): (bool, impl FnOnce() -> DmaObserved),
    out: &mut dyn Sink,
    start: &mut Option<Start<'l>>,
) -> Result<Judged, Unjudged> {
    let allowed = [pci_address(&device.entry().bdf).ok_or("the volume's PCI address")?];
    let core = core_below(spdk_sys::RTE_MAX_LCORE)?;
    let limits = limits()?;
    // The policy and FRAME-HELD are held to the posture ahead of the arena and the environment: a start that ends
    // here has built no arena, and the environment is not initialized with the volume's address.
    posture_admitted(observed, DmaPolicy { allow_no_iommu })?;
    let pool = Path::new(POOL);
    let files = allow_no_iommu.then(|| lock.held_start(pool));
    let files = files.transpose().map_err(|error| {
        let pool = pool.display();
        format!("held memory: the state directory's name under the hugepage pool {pool}: {error}")
    })?;
    let start = match admitted(host, lock, pool, files, 1) {
        Ok(admitted) => start.insert(admitted),
        Err(Unadmitted::Refused(refusal)) => return Err(Unjudged::Held(refusal.to_string())),
        Err(Unadmitted::Error(error)) => return Err(error.into()),
    };
    let arena = inspection_arena(LinuxPlatform, limits, start.files())?;
    let config = EnvConfig {
        core,
        hugepage_dir: Path::new(POOL),
        allowed: &allowed,
    };
    if let Err(error) = start.mark() {
        return Err(behind(error, release(arena)).into());
    }
    let env = match environment(|log| Environment::initialize_held(&config, start.files(), log)) {
        Ok(env) => env,
        Err(error) => return Err(behind(error, release(arena)).into()),
    };
    let registration = match ArenaRegistration::register(&env, &arena, start.policy()) {
        Ok(registration) => registration,
        Err(error) => {
            let failure = unstepped(
                registration_refusal(&error, allow_no_iommu),
                teardown_watchdog,
                |watchdog| env.finish(watchdog),
                || release(arena),
            );
            return Err(failure.into());
        }
    };
    let stepped = start.opening(device.entry(), || {
        step::<Spdk>(
            host,
            lock,
            registration,
            provenance,
            (device, Some(claim)),
            limits,
            out,
            reserved,
        )
    })?;
    concluded_for(
        start,
        stepped,
        |watchdog| env.finish(watchdog),
        || release(arena),
    )
}

pub(super) fn concluded_for<E: std::fmt::Debug>(
    start: &mut Start<'_>,
    stepped: Stepped,
    finish: impl FnOnce(&Watchdog) -> Result<(), E>,
    release: impl FnOnce() -> Result<(), String>,
) -> Result<Judged, Unjudged> {
    concluded(stepped, finish, || {
        release()?;
        start.unattached();
        Ok(())
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Deadline {
    Attach,
    Stop,
    Teardown,
}

impl Deadline {
    pub(super) fn bound(self) -> Duration {
        match self {
            Self::Attach | Self::Stop => PHASE,
            Self::Teardown => TEARDOWN,
        }
    }
}

pub(super) fn reserved(deadline: Deadline) -> Result<Reserved, String> {
    let expired = match deadline {
        Deadline::Attach | Deadline::Stop => "the acceptance step outlived its deadline",
        Deadline::Teardown => TEARDOWN_EXPIRED,
    };
    parking_reserved(deadline.bound(), expired)
}

/// The final checkpoint of a phase's deadline: `Ok` when the phase returned inside it. A deadline that passed, by
/// the worker's decision or by this checkpoint's reading of the clock, is contained: the drop of `deadline` joins
/// the worker behind its supervisor's containment. `claim` is the step's share of the device lock: an expired
/// phase leaks it, so the lock stays held for the life of the process.
///
/// # Errors
///
/// The phase outlived its deadline and the supervisor's containment returned.
fn inside(deadline: Watchdog, phase: &str, claim: &mut Option<DeviceLock>) -> Result<(), String> {
    match deadline.disarm() {
        Disarm::Ended => Ok(()),
        Disarm::Expired => {
            std::mem::forget(claim.take());
            Err(format!("{phase}: the phase outlived its deadline"))
        }
    }
}

pub(super) fn concluded<E: std::fmt::Debug>(
    stepped: Stepped,
    finish: impl FnOnce(&Watchdog) -> Result<(), E>,
    release: impl FnOnce() -> Result<(), String>,
) -> Result<Judged, Unjudged> {
    let Stepped {
        judged,
        watchdog,
        printed,
    } = stepped;
    let finished = torn_down(watchdog, finish, release);
    match printed {
        Ok(()) => Ok(finished.map(|()| judged)?),
        Err(unjudged) => Err(unjudged.behind(finished)),
    }
}

pub(super) fn unstepped<E: std::fmt::Debug>(
    error: String,
    arm: impl FnOnce() -> Result<Watchdog, String>,
    finish: impl FnOnce(&Watchdog) -> Result<(), E>,
    release: impl FnOnce() -> Result<(), String>,
) -> String {
    behind(
        error,
        arm().and_then(|watchdog| torn_down(watchdog, finish, release)),
    )
}

fn joined(printed: &Result<(), Unjudged>, error: String) -> Unjudged {
    match printed {
        Ok(()) => Unjudged::Error(error),
        Err(unjudged) => unjudged.clone().behind(Err(error)),
    }
}

/// Arms the teardown watchdog behind any print the caller made, so the print's bound spends none of its deadline, and
/// unregisters `registration` under it. On an error the environment still counts the registration, and the caller
/// runs no finish and no release.
fn refused(
    registration: ArenaRegistration<'_>,
    printed: Result<(), Unjudged>,
    arm: impl FnOnce() -> Result<Watchdog, String>,
) -> Result<Stepped, Unjudged> {
    let (watchdog, _) = unregistered(registration, arm).map_err(|error| joined(&printed, error))?;
    Ok(Stepped {
        judged: Judged::Refused,
        watchdog,
        printed,
    })
}

/// `reported` prints the [`OpenReport`] for `attached` and returns the report's verdict alongside the print result.
pub(super) fn reported(
    out: &mut dyn Sink,
    provenance: Provenance<'_>,
    device: Named<'_>,
    attached: Result<&DeviceAcceptance, &SpdkAttachError>,
) -> (Judged, Result<(), Unjudged>) {
    match OpenReport::of(device, provenance, attached) {
        Ok(report) => {
            let judged = if report.accepted() {
                Judged::Accepted
            } else {
                Judged::Refused
            };
            (judged, printed(out, &report))
        }
        Err(unreported) => {
            let error = match unreported {
                Unreported::Unread => UNREAD.to_owned(),
                Unreported::Changed => CHANGED.to_owned(),
                Unreported::Moved(record) => moved(record, device.entry()),
            };
            (Judged::Refused, Err(Unjudged::Error(error)))
        }
    }
}

/// Attaches for inspection, prints the record or the refusal, and stops the driver. The attach and the stop each
/// run under a deadline of [`PHASE`] that begins ahead of the phase's first native call and [`inside`] ends
/// at the phase's return, so a native call that has not returned when the deadline passes ends in the supervisor's
/// containment. The print between the two runs under no deadline; its sink bounds it.
///
/// Ahead of the attach, the step reserves the teardown's worker and then the attach's and the stop's. An attach or
/// a stop worker that cannot start is a refusal: the step unregisters under the teardown's worker and returns
/// `Judged::Refused` with the worker's error as its print result.
///
/// # Errors
///
/// The teardown's worker cannot start: the error returns ahead of every native call and print of the step, with
/// the registration still counted. Containment returns after a phase deadline, or the stop or the unregistration
/// fails. Behind each error the caller skips `finish` and `release`.
#[expect(
    clippy::too_many_arguments,
    reason = "the step takes the reservation of its deadlines with its host, device, limits and output"
)]
pub(super) fn step<N: Native>(
    host: &Host,
    lock: &OwnerLock,
    mut registration: ArenaRegistration<'_>,
    provenance: Provenance<'_>,
    (device, claim): (Named<'_>, Option<DeviceClaim>),
    limits: ReservationLimits,
    out: &mut dyn Sink,
    reserve: impl Fn(Deadline) -> Result<Reserved, String>,
) -> Result<Stepped, Unjudged> {
    let teardown = reserve(Deadline::Teardown)?;
    let teardown = move || Ok(teardown.begin());
    if Serving::requested() {
        return refused(registration, Err(stopped()), teardown);
    }
    let phases =
        reserve(Deadline::Attach).and_then(|attaching| Ok((attaching, reserve(Deadline::Stop)?)));
    let (attaching, stopping) = match phases {
        Ok(phases) => phases,
        Err(error) => return refused(registration, Err(Unjudged::Error(error)), teardown),
    };
    let attaching = attaching.begin();
    let mut share = None;
    let within = Within {
        deadline: &attaching,
        claim: &mut share,
    };
    let attached = attach::<N>(
        host,
        lock,
        &mut registration,
        provenance,
        device.entry(),
        limits,
        (within, claim),
    );
    inside(attaching, "attach", &mut share)?;
    if attached.is_err() {
        share = None;
    }
    let (judged, printed) = if Serving::requested() {
        (Judged::Refused, Err(stopped()))
    } else {
        let attached = attached.as_ref().map(|disk| disk.acceptance());
        reported(out, provenance, device, attached)
    };
    let Ok(disk) = attached else {
        return refused(registration, printed, teardown);
    };
    let stopping = stopping.begin();
    let stopped = disk.stop(registration, SMOKE.patience, &stopping, teardown);
    inside(stopping, "stop", &mut share).map_err(|error| joined(&printed, error))?;
    let watchdog = stopped.map_err(|error| joined(&printed, error))?;
    Ok(Stepped {
        judged,
        watchdog,
        printed,
    })
}

pub(super) fn attach<'l, N: Native>(
    host: &Host,
    lock: &'l OwnerLock,
    registration: &mut ArenaRegistration<'_>,
    provenance: Provenance<'_>,
    nvme: &NvmeBinding,
    limits: ReservationLimits,
    claimed: (Within<'_>, Option<DeviceClaim>),
) -> Result<Inspected<'l, N>, SpdkAttachError> {
    attach_or_hold(registration, |registration| {
        let read = (provenance, nvme);
        SpdkDisk::<N>::inspect_within(host, lock, registration, SPDK, read, limits, claimed)
    })
}

fn bound(
    address: &str,
    kind: impl Display,
    serial: &str,
    nsid: u32,
    pci: (u16, u16),
    geometry: (u32, u64),
) -> String {
    let (sector_size, capacity) = geometry;
    format!(
        "{address} kind={kind} serial={serial} nsid={nsid} pci={} sector_size={sector_size} capacity={capacity}",
        format_pci(pci)
    )
}

/// The error of a record that was formed for another device than the checked read records
/// ([`DeviceAcceptance::formed_for`]).
fn moved(record: &DeviceAcceptance, nvme: &NvmeBinding) -> String {
    let connected = record.identity();
    format!(
        "mappings: the attach connected {}, the checked read records {} volume={}",
        bound(
            &connected.address,
            record.kind(),
            &connected.serial,
            connected.nsid,
            connected.pci,
            (connected.sector_size, connected.capacity),
        ),
        bound(
            &nvme.bdf,
            nvme.kind,
            &nvme.serial,
            nvme.nsid,
            nvme.pci,
            (nvme.sector_size, nvme.capacity),
        ),
        nvme.volume,
    )
}

pub(super) fn printed(out: &mut dyn Sink, text: &dyn Display) -> Result<(), Unjudged> {
    out.print(format!("{text}\n"))
        .map_err(|error| Unjudged::Undelivered(format!("standard output: {error}")))
}
