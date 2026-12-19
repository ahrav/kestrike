//! The device acceptance mode of `kestrike-soak`, which prints the bound device's acceptance record or attach refusal.
//!
//! The mode's attach and its stop each run under a watchdog deadline of [`PHASE`], and its teardown under the
//! teardown watchdog. The mode returns a judgment only where each of the three ended inside its deadline. A native
//! call that has not returned when its deadline passes, and a phase that returns past it, end in the watchdog
//! supervisor's containment, which parks the process with the custody it still holds.

use std::fmt::Display;
use std::io::Write;
use std::path::Path;
use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;

use super::SMOKE;
use super::bound::{
    Recorded, SPDK, current_cpu, inspection_arena, owner_lock, recorded, release, torn_down,
};
use crate::bind::{DeviceLock, Host, NvmeBinding, OwnerLock, format_pci};
use crate::native::{
    ArenaRegistration, Disarm, DmaPolicy, EnvConfig, Environment, Reserved, Watchdog, pci_address,
};
use crate::net::serving::Serving;
use crate::storage::device::Spdk;
use crate::storage::device::connect::{
    Inspected, Within, attach_or_hold, file_size_signal_blocked, parking_reserved,
    teardown_reserved, teardown_watchdog, unregistered,
};
use crate::storage::{
    BufferArena, DeviceAcceptance, EngineBudget, LinuxPlatform, Named, Native, OpenReport,
    Provenance, ReservationLimits, SpdkAttachError, SpdkDisk, Unreported,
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
}

impl Unjudged {
    pub fn status(&self) -> u8 {
        match self {
            Self::Error(_) => 2,
            Self::Undelivered(_) => 3,
        }
    }

    fn behind(self, cleanup: Result<(), String>) -> Self {
        match self {
            Self::Error(error) => Self::Error(behind(error, cleanup)),
            Self::Undelivered(error) => Self::Undelivered(behind(error, cleanup)),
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
            let (Unjudged::Error(error) | Unjudged::Undelivered(error)) = &unjudged;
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

pub(super) const STOPPED: &str = "SIGTERM: the acceptance mode stopped before it printed a record";

pub(super) const UNBLOCKED: &str =
    "SIGXFSZ: the acceptance mode could not block the signal on its owner thread";

/// The deadline of the step's attach and of its stop, each armed for its own phase: the stop's patience, which is
/// also the admin timeout the attach's commands run under.
pub(super) const PHASE: Duration = SMOKE.patience;

const _: () = assert!(PHASE.as_micros() == SPDK.timeout_admin_us as u128);

/// The reservation share allows two registrants and two commands.
pub(super) fn limits() -> Result<ReservationLimits, String> {
    ReservationLimits::new(2, 2, 10, 10).map_err(|error| format!("reservation limits: {error:?}"))
}

fn behind(error: String, cleanup: Result<(), String>) -> String {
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

pub(super) fn output() -> Result<Threaded, Unjudged> {
    use std::os::fd::AsFd;
    let undelivered =
        |error: std::io::Error| Unjudged::Undelivered(format!("standard output: {error}"));
    let descriptor = (std::io::stdout().as_fd().try_clone_to_owned()).map_err(undelivered)?;
    Threaded::new(std::fs::File::from(descriptor), SMOKE.patience).map_err(undelivered)
}

pub(super) fn accepted<L: std::borrow::Borrow<OwnerLock>>(
    host: &Host,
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
    } = recorded(host, lock)?;
    let device = Named::of(&nvme).map_err(|error| format!("mappings: {error:?}"))?;
    let provenance = Provenance {
        instance: &instance,
        boot: &boot,
    };
    open(lock, provenance, device, &mut out)
}

pub fn device_acceptance(mappings: &Path, allow_no_iommu: bool) -> Result<Judged, Unjudged> {
    if !file_size_signal_blocked() {
        return Err(UNBLOCKED.into());
    }
    let host = Host::system();
    accepted(
        &host,
        || owner_lock(mappings),
        |lock, provenance, device, out| {
            opened(&host, lock, provenance, device, allow_no_iommu, out)
        },
    )
}

fn opened(
    host: &Host,
    lock: &OwnerLock,
    provenance: Provenance<'_>,
    device: Named<'_>,
    allow_no_iommu: bool,
    out: &mut dyn Sink,
) -> Result<Judged, Unjudged> {
    let allowed = [pci_address(&device.entry().bdf).ok_or("the volume's PCI address")?];
    let core = current_cpu().ok_or("the current CPU")?;
    let limits = limits()?;
    let arena = inspection_arena(LinuxPlatform, &mut EngineBudget::new(usize::MAX), limits)?;
    let env = match Environment::initialize(&EnvConfig {
        core,
        hugepage_dir: Path::new("/dev/hugepages"),
        allowed: &allowed,
    }) {
        Ok(env) => env,
        Err(error) => {
            return Err(behind(format!("environment: {error:?}"), release(arena)).into());
        }
    };
    let _serving = match Serving::try_installed() {
        Ok(serving) => serving,
        Err(error) => return Err(torn_behind(format!("SIGTERM: {error}"), env, arena).into()),
    };
    let registration = match ArenaRegistration::register(&env, &arena, DmaPolicy { allow_no_iommu })
    {
        Ok(registration) => registration,
        Err(error) => {
            return Err(torn_behind(format!("registration: {error:?}"), env, arena).into());
        }
    };
    let stepped = step::<Spdk>(
        host,
        lock,
        registration,
        provenance,
        device,
        limits,
        out,
        reserved,
    )?;
    concluded(stepped, |watchdog| env.finish(watchdog), || release(arena))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Deadline {
    Attach,
    Stop,
    Teardown,
}

pub(super) fn reserved(deadline: Deadline) -> Result<Reserved, String> {
    match deadline {
        Deadline::Attach | Deadline::Stop => {
            parking_reserved(PHASE, "the acceptance step outlived its deadline")
        }
        Deadline::Teardown => teardown_reserved(),
    }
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

fn torn_behind(error: String, env: Environment, arena: BufferArena<LinuxPlatform>) -> String {
    unstepped(
        error,
        teardown_watchdog,
        |watchdog| env.finish(watchdog),
        || release(arena),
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
    device: Named<'_>,
    limits: ReservationLimits,
    out: &mut dyn Sink,
    reserve: impl Fn(Deadline) -> Result<Reserved, String>,
) -> Result<Stepped, Unjudged> {
    let teardown = reserve(Deadline::Teardown)?;
    let teardown = move || Ok(teardown.begin());
    if Serving::requested() {
        return refused(registration, Err(STOPPED.into()), teardown);
    }
    let phases =
        reserve(Deadline::Attach).and_then(|attaching| Ok((attaching, reserve(Deadline::Stop)?)));
    let (attaching, stopping) = match phases {
        Ok(phases) => phases,
        Err(error) => return refused(registration, Err(Unjudged::Error(error)), teardown),
    };
    let attaching = attaching.begin();
    let mut claim = None;
    let within = Within {
        deadline: &attaching,
        claim: &mut claim,
    };
    let attached = attach::<N>(
        host,
        lock,
        &mut registration,
        provenance,
        device.entry(),
        limits,
        within,
    );
    inside(attaching, "attach", &mut claim)?;
    let requested = Serving::requested();
    let disk = match attached {
        Ok(disk) => disk,
        Err(error) => {
            drop(claim);
            let printed = if requested {
                Err(STOPPED.into())
            } else {
                reported(out, provenance, device, Err(&error)).1
            };
            return refused(registration, printed, teardown);
        }
    };
    let (judged, printed) = if requested {
        (Judged::Refused, Err(STOPPED.into()))
    } else {
        reported(out, provenance, device, Ok(disk.acceptance()))
    };
    let stopping = stopping.begin();
    let stopped = disk.stop(registration, SMOKE.patience, &stopping, teardown);
    inside(stopping, "stop", &mut claim).map_err(|error| joined(&printed, error))?;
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
    within: Within<'_>,
) -> Result<Inspected<'l, N>, SpdkAttachError> {
    attach_or_hold(registration, |registration| {
        let read = (provenance, nvme);
        SpdkDisk::<N>::inspect_within(host, lock, registration, SPDK, read, limits, within)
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

/// `print` returns once the write of `record` has ended or the sink's bound has passed.
pub(super) trait Sink {
    fn print(&mut self, record: String) -> std::io::Result<()>;
}

/// `Threaded` writes its records on one thread, which owns the writer and drops it, and waits `patience` for each
/// write to end. A write that outlasts `patience` keeps that thread, and the record can reach the writer after
/// `print` has returned its error.
/// The thread blocks `SIGXFSZ` on itself before it writes, so a record written past the file size limit is the
/// output error `EFBIG`, and the process keeps its custody. A thread whose mask call fails skips the write and
/// returns an output error.
pub(super) struct Threaded {
    records: Option<std::sync::mpsc::Sender<String>>,
    written: std::sync::mpsc::Receiver<std::io::Result<()>>,
    patience: Duration,
}

impl Threaded {
    pub(super) fn new<W: Write + Send + 'static>(
        mut writer: W,
        patience: Duration,
    ) -> std::io::Result<Self> {
        let (records, queued) = std::sync::mpsc::channel::<String>();
        let (ended, written) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("acceptance-output".to_owned())
            .spawn(move || {
                let blocked = file_size_signal_blocked();
                for record in queued {
                    let result = if blocked {
                        writer
                            .write_all(record.as_bytes())
                            .and_then(|()| writer.flush())
                    } else {
                        Err(std::io::Error::other(
                            "the output thread could not block SIGXFSZ",
                        ))
                    };
                    if ended.send(result).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self {
            records: Some(records),
            written,
            patience,
        })
    }
}

impl Sink for Threaded {
    fn print(&mut self, record: String) -> std::io::Result<()> {
        let unheard = || std::io::Error::other("the writer ended with no result");
        let records = (self.records.as_ref())
            .ok_or_else(|| std::io::Error::other("an earlier write is still in flight"))?;
        records.send(record).map_err(|_| unheard())?;
        match self.written.recv_timeout(self.patience) {
            Ok(written) => written,
            Err(RecvTimeoutError::Timeout) => {
                self.records = None;
                Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    format!("the write did not end within {:?}", self.patience),
                ))
            }
            Err(RecvTimeoutError::Disconnected) => {
                self.records = None;
                Err(unheard())
            }
        }
    }
}

pub(super) fn printed(out: &mut dyn Sink, text: &dyn Display) -> Result<(), Unjudged> {
    out.print(format!("{text}\n"))
        .map_err(|error| Unjudged::Undelivered(format!("standard output: {error}")))
}
