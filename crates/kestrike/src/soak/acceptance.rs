//! The device acceptance mode of `kestrike-soak`, which prints the bound device's acceptance record or attach refusal.

use std::fmt::Display;
use std::io::Write;
use std::path::Path;
use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;

use super::SMOKE;
use super::bound::{Recorded, SPDK, arena, current_cpu, owner_lock, recorded, release, torn_down};
use crate::bind::{Host, NvmeBinding, OwnerLock, format_pci};
use crate::failover::admission::AdmissionError;
use crate::native::{ArenaRegistration, DmaPolicy, EnvConfig, Environment, Watchdog, pci_address};
use crate::net::serving::Serving;
use crate::storage::device::Spdk;
use crate::storage::device::connect::{Inspected, attach_or_hold, teardown_watchdog};
use crate::storage::{
    BufferArena, DeviceAcceptance, EngineBudget, LinuxPlatform, Native, OpenReason, Provenance,
    ReservationLimits, SpdkAttachError, SpdkDisk,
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

/// For a judgment from [`device_acceptance`], `exit_status` returns `Judged::status`. For an error it returns 2 and
/// the line for standard error.
pub fn exit_status(outcome: Result<Judged, String>) -> (u8, Option<String>) {
    match outcome {
        Ok(judged) => (judged.status(), None),
        Err(error) => (2, Some(format!("kestrike-soak: {error}"))),
    }
}

pub(super) struct Stepped {
    pub(super) judged: Judged,
    pub(super) watchdog: Option<Watchdog>,
    pub(super) printed: Result<(), String>,
}

pub(super) const CHANGED: &str =
    "mappings: the connect read another instance, boot or binding than the checked read";

pub(super) const UNREAD: &str = "mappings: the connect read no mappings record";

pub(super) const STOPPED: &str = "SIGTERM: the acceptance mode stopped before it printed a record";

/// The reservation share allows two registrants and two commands.
pub(super) fn limits() -> Result<ReservationLimits, String> {
    ReservationLimits::new(2, 2, 10, 10).map_err(|error| format!("reservation limits: {error:?}"))
}

fn released(error: String, arena: BufferArena<LinuxPlatform>) -> String {
    match release(arena) {
        Ok(()) => error,
        Err(failure) => format!("{error}; {failure}"),
    }
}

pub fn device_acceptance(mappings: &Path, allow_no_iommu: bool) -> Result<Judged, String> {
    let lock = owner_lock(mappings)?;
    let host = Host::system();
    let Recorded {
        instance,
        boot,
        nvme,
    } = recorded(&host, &lock)?;
    let allowed = [pci_address(&nvme.bdf).ok_or("the volume's PCI address")?];
    let core = current_cpu().ok_or("the current CPU")?;
    let provenance = Provenance {
        instance: &instance,
        boot: &boot,
    };
    let limits = limits()?;
    let arena = arena(LinuxPlatform, &mut EngineBudget::new(usize::MAX), limits)?;
    let env = match Environment::initialize(&EnvConfig {
        core,
        hugepage_dir: Path::new("/dev/hugepages"),
        allowed: &allowed,
    }) {
        Ok(env) => env,
        Err(error) => return Err(released(format!("environment: {error:?}"), arena)),
    };
    let _serving = match Serving::try_installed() {
        Ok(serving) => serving,
        Err(error) => {
            let error = format!("SIGTERM: {error}");
            return Err(unstepped(
                error,
                teardown_watchdog,
                |watchdog| env.finish(watchdog),
                || release(arena),
            ));
        }
    };
    let registration = match ArenaRegistration::register(&env, &arena, DmaPolicy { allow_no_iommu })
    {
        Ok(registration) => registration,
        Err(error) => {
            let error = format!("registration: {error:?}");
            return Err(unstepped(
                error,
                teardown_watchdog,
                |watchdog| env.finish(watchdog),
                || release(arena),
            ));
        }
    };
    let mut out = Threaded::new(std::io::stdout(), SMOKE.patience);
    let mut stepped = step::<Spdk>(
        &host,
        &lock,
        registration,
        provenance,
        &nvme,
        limits,
        &mut out,
    )?;
    let finished = (stepped.watchdog.take())
        .map(|watchdog| torn_down(watchdog, |watchdog| env.finish(watchdog), || release(arena)));
    concluded(stepped, finished)
}

pub(super) fn concluded(
    stepped: Stepped,
    finished: Option<Result<(), String>>,
) -> Result<Judged, String> {
    let failures = [stepped.printed.err(), finished.and_then(Result::err)];
    match failures
        .into_iter()
        .flatten()
        .reduce(|first, then| format!("{first}; {then}"))
    {
        Some(error) => Err(error),
        None => Ok(stepped.judged),
    }
}

pub(super) fn unstepped<E: std::fmt::Debug>(
    error: String,
    arm: impl FnOnce() -> Result<Watchdog, String>,
    finish: impl FnOnce(&Watchdog) -> Result<(), E>,
    release: impl FnOnce() -> Result<(), String>,
) -> String {
    match arm().and_then(|watchdog| torn_down(watchdog, finish, release)) {
        Ok(()) => error,
        Err(failure) => format!("{error}; {failure}"),
    }
}

fn joined(printed: &Result<(), String>, error: String) -> String {
    match printed {
        Ok(()) => error,
        Err(output) => format!("{output}; {error}"),
    }
}

fn refused(
    registration: ArenaRegistration<'_>,
    printed: Result<(), String>,
) -> Result<Stepped, String> {
    let watchdog = teardown_watchdog().map_err(|error| joined(&printed, error))?;
    registration
        .unregister(&watchdog)
        .map_err(|retained| joined(&printed, format!("unregister: {:?}", retained.error)))?;
    Ok(Stepped {
        judged: Judged::Refused,
        watchdog: Some(watchdog),
        printed,
    })
}

pub(super) fn step<N: Native>(
    host: &Host,
    lock: &OwnerLock,
    mut registration: ArenaRegistration<'_>,
    provenance: Provenance<'_>,
    nvme: &NvmeBinding,
    limits: ReservationLimits,
    out: &mut dyn Sink,
) -> Result<Stepped, String> {
    if Serving::requested() {
        return refused(registration, Err(STOPPED.to_owned()));
    }
    let attached = attach::<N>(host, lock, &mut registration, provenance, nvme, limits);
    if Serving::requested() {
        return match attached {
            Ok(disk) => {
                let printed = Err(STOPPED.to_owned());
                let watchdog = disk
                    .stop(registration, SMOKE.patience)
                    .map_err(|error| joined(&printed, error))?;
                Ok(Stepped {
                    judged: Judged::Refused,
                    watchdog: Some(watchdog),
                    printed,
                })
            }
            Err(_) => refused(registration, Err(STOPPED.to_owned())),
        };
    }
    let disk = match attached {
        Ok(disk) => disk,
        Err(SpdkAttachError::Unsupplied(record)) => {
            let printed =
                moved(&record, nvme).and_then(|()| printed(out, &record.report(provenance)));
            return refused(registration, printed);
        }
        Err(SpdkAttachError::Authority(AdmissionError::Binding)) => {
            return refused(registration, Err(CHANGED.to_owned()));
        }
        Err(SpdkAttachError::Mappings) => return refused(registration, Err(UNREAD.to_owned())),
        Err(error) => {
            let reason = OpenReason::Driver(error);
            let printed = printed(out, &format_args!("kestrike-soak: attach: {reason}"));
            return refused(registration, printed);
        }
    };
    let record = disk.acceptance();
    let judged = if record.accepted() {
        Judged::Accepted
    } else {
        Judged::Refused
    };
    let printed = moved(record, nvme).and_then(|()| printed(out, &record.report(provenance)));
    let watchdog = disk
        .stop(registration, SMOKE.patience)
        .map_err(|error| joined(&printed, error))?;
    Ok(Stepped {
        judged,
        watchdog: Some(watchdog),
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
) -> Result<Inspected<'l, N>, SpdkAttachError> {
    attach_or_hold(registration, |registration| {
        SpdkDisk::<N>::inspect(host, lock, registration, SPDK, provenance, nvme, limits)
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

pub(super) fn moved(record: &DeviceAcceptance, nvme: &NvmeBinding) -> Result<(), String> {
    let connected = record.identity();
    let same = connected.address == nvme.bdf
        && record.kind() == nvme.kind
        && connected.serial == nvme.serial
        && connected.nsid == nvme.nsid
        && connected.pci == nvme.pci
        && connected.sector_size == nvme.sector_size
        && connected.capacity == nvme.capacity;
    if same {
        return Ok(());
    }
    Err(format!(
        "mappings: the attach connected {}, the checked read records {}",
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
    ))
}

/// `print` returns once the write of `record` has ended or the sink's bound has passed.
pub(super) trait Sink {
    fn print(&mut self, record: String) -> std::io::Result<()>;
}

/// `Threaded` writes each record on a thread of its own and waits `patience` for the write to end. A write that
/// outlasts `patience` keeps its thread, and the record can reach the writer after `print` has returned its error.
/// `print` returns "an earlier write is still in flight" if the timed-out write still holds the writer.
pub(super) struct Threaded<W> {
    writer: Option<W>,
    patience: Duration,
}

impl<W> Threaded<W> {
    pub(super) fn new(writer: W, patience: Duration) -> Self {
        Self {
            writer: Some(writer),
            patience,
        }
    }
}

impl<W: Write + Send + 'static> Sink for Threaded<W> {
    fn print(&mut self, record: String) -> std::io::Result<()> {
        let mut writer = (self.writer.take())
            .ok_or_else(|| std::io::Error::other("an earlier write is still in flight"))?;
        let (ended, end) = std::sync::mpsc::channel();
        let writing = std::thread::Builder::new()
            .name("acceptance-output".to_owned())
            .spawn(move || {
                let written = writer
                    .write_all(record.as_bytes())
                    .and_then(|()| writer.flush());
                let _ = ended.send((written, writer));
            })?;
        match end.recv_timeout(self.patience) {
            Ok((written, writer)) => {
                self.writer = Some(writer);
                let _ = writing.join();
                written
            }
            Err(RecvTimeoutError::Timeout) => {
                std::mem::forget(writing);
                Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    format!("the write did not end within {:?}", self.patience),
                ))
            }
            Err(RecvTimeoutError::Disconnected) => {
                let _ = writing.join();
                Err(std::io::Error::other("the writer ended with no result"))
            }
        }
    }
}

pub(super) fn printed(out: &mut dyn Sink, text: &dyn Display) -> Result<(), String> {
    out.print(format!("{text}\n"))
        .map_err(|error| format!("standard output: {error}"))
}
