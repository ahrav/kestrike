//! The device acceptance mode of `kestrike-soak`, which prints the bound device's acceptance record or attach refusal.

use std::fmt::Display;
use std::io::Write;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
use std::path::Path;
use std::time::{Duration, Instant};

use super::SMOKE;
use super::bound::{Recorded, SPDK, arena, current_cpu, owner_lock, recorded, release, torn_down};
use crate::bind::{Host, NvmeBinding, OwnerLock, format_pci, poll};
use crate::failover::admission::AdmissionError;
use crate::native::{ArenaRegistration, DmaPolicy, EnvConfig, Environment, Watchdog, pci_address};
use crate::net::serving::Serving;
use crate::storage::device::Spdk;
use crate::storage::device::connect::{Inspected, attach_or_hold};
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
    let mut out = Output::of(std::io::stdout().as_fd())
        .map_err(|error| format!("standard output: {error}"))?;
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
        Err(error) => return Err(released(format!("SIGTERM: {error}"), arena)),
    };
    let registration = match ArenaRegistration::register(&env, &arena, DmaPolicy { allow_no_iommu })
    {
        Ok(registration) => registration,
        Err(error) => return Err(released(format!("registration: {error:?}"), arena)),
    };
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

pub(super) fn step<N: Native>(
    host: &Host,
    lock: &OwnerLock,
    mut registration: ArenaRegistration<'_>,
    provenance: Provenance<'_>,
    nvme: &NvmeBinding,
    limits: ReservationLimits,
    out: &mut dyn Sink,
) -> Result<Stepped, String> {
    let refused = |printed| Stepped {
        judged: Judged::Refused,
        watchdog: None,
        printed,
    };
    let disk = match attach::<N>(host, lock, &mut registration, provenance, nvme, limits) {
        Ok(disk) => disk,
        Err(SpdkAttachError::Unsupplied(record)) => {
            let printed =
                moved(&record, nvme).and_then(|()| print(out, &record.report(provenance)));
            return Ok(refused(printed));
        }
        Err(SpdkAttachError::Authority(AdmissionError::Binding)) => {
            return Ok(refused(Err(CHANGED.to_owned())));
        }
        Err(SpdkAttachError::Mappings) => return Ok(refused(Err(UNREAD.to_owned()))),
        Err(error) => {
            let reason = OpenReason::Driver(error);
            let printed = print(out, &format_args!("kestrike-soak: attach: {reason}"));
            return Ok(refused(printed));
        }
    };
    let record = disk.acceptance();
    let judged = if record.accepted() {
        Judged::Accepted
    } else {
        Judged::Refused
    };
    let printed = moved(record, nvme).and_then(|()| print(out, &record.report(provenance)));
    let watchdog = disk
        .stop(registration, SMOKE.patience)
        .map_err(|error| match &printed {
            Ok(()) => error,
            Err(output) => format!("{output}; {error}"),
        })?;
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

/// `ready` waits up to `patience` for room for a write and returns whether the sink has it.
pub(super) trait Sink: Write {
    fn ready(&mut self, patience: Duration) -> std::io::Result<bool>;
}

/// `Output` writes to a duplicate of the descriptor given to [`Output::of`], so the step's writes bypass the
/// standard stream's line buffer.
pub(super) struct Output(std::fs::File);

impl Output {
    pub(super) fn of(sink: BorrowedFd<'_>) -> std::io::Result<Self> {
        sink.try_clone_to_owned().map(|owned| Self(owned.into()))
    }
}

impl Write for Output {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}

impl Sink for Output {
    fn ready(&mut self, patience: Duration) -> std::io::Result<bool> {
        writable(self.0.as_fd(), patience)
    }
}

/// `writable` polls `sink` for `POLLOUT` until it reads ready or `patience` has passed. A closed or failed
/// descriptor reads ready, so the write that follows reports it.
pub(super) fn writable(sink: BorrowedFd<'_>, patience: Duration) -> std::io::Result<bool> {
    let waiting = Instant::now();
    loop {
        let left = patience.saturating_sub(waiting.elapsed());
        let [ready] = poll([(Some(sink.as_raw_fd()), libc::POLLOUT)], left)?;
        if ready || waiting.elapsed() >= patience {
            return Ok(ready);
        }
    }
}

fn print(out: &mut dyn Sink, text: &dyn Display) -> Result<(), String> {
    printed(out, text, SMOKE.patience)
}

pub(super) fn printed(
    out: &mut dyn Sink,
    text: &dyn Display,
    patience: Duration,
) -> Result<(), String> {
    let output = |error: std::io::Error| format!("standard output: {error}");
    let record = format!("{text}\n");
    let (waiting, mut left) = (Instant::now(), record.as_bytes());
    while !left.is_empty() {
        let room = out
            .ready(patience.saturating_sub(waiting.elapsed()))
            .map_err(output)?;
        if !room {
            return Err(format!(
                "standard output: no room for a write within {patience:?}"
            ));
        }
        match out.write(&left[..left.len().min(libc::PIPE_BUF)]) {
            Ok(0) => return Err(output(std::io::ErrorKind::WriteZero.into())),
            Ok(taken) => left = &left[taken..],
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => return Err(output(error)),
        }
    }
    out.flush().map_err(output)
}
