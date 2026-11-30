//! The device acceptance mode of `kestrike-soak`, which prints the bound device's acceptance record or attach refusal.

use std::fmt::Display;
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use super::SMOKE;
use super::bound::{Recorded, SPDK, arena, current_cpu, owner_lock, recorded, release};
use crate::bind::{Host, NvmeBinding, OwnerLock, format_pci};
use crate::entropy::{EntropyError, os_entropy};
use crate::failover::evidence::Pair;
use crate::failover::identity::{Exhid, Key};
use crate::native::{ArenaRegistration, DmaPolicy, EnvConfig, Environment, Watchdog, pci_address};
use crate::net::serving::Serving;
use crate::storage::device::Spdk;
use crate::storage::device::connect::{Inspected, attach_or_hold};
use crate::storage::{
    BufferArena, DeviceAcceptance, EngineBudget, LinuxPlatform, Native, Provenance,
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

pub(super) struct Stepped {
    pub(super) judged: Judged,
    pub(super) watchdog: Option<Watchdog>,
    pub(super) printed: Result<(), String>,
}

/// `KEY` encodes epoch 1 and incarnation 1.
const KEY: u64 = 1 << 32 | 1;

const DRAWS: usize = 4;

/// The reservation share allows two registrants and two commands.
pub(super) fn limits() -> Result<ReservationLimits, String> {
    ReservationLimits::new(2, 2, 10, 10).map_err(|error| format!("reservation limits: {error:?}"))
}

pub(super) fn drawn(
    mut fill: impl FnMut(&mut [u8; 16]) -> Result<(), EntropyError>,
) -> Result<Pair, String> {
    let key = Key::decode(KEY).map_err(|error| format!("key: {error:?}"))?;
    for _ in 0..DRAWS {
        let mut bytes = [0; 16];
        fill(&mut bytes).map_err(|error| format!("host identifier: {error:?}"))?;
        if let Ok(exhid) = Exhid::new(bytes) {
            return Ok(Pair { exhid, key });
        }
    }
    Err(format!("host identifier: {DRAWS} draws read zero"))
}

/// Whether the last component of `mappings`, compared byte for byte, is `mappings`. A path that ends in `mappings/`
/// or `mappings/.` fails the comparison.
pub fn names_mappings(mappings: &Path) -> bool {
    let bytes = mappings.as_os_str().as_bytes();
    bytes == b"mappings" || bytes.ends_with(b"/mappings")
}

fn released(error: String, arena: BufferArena<LinuxPlatform>) -> String {
    match release(arena) {
        Ok(()) => error,
        Err(failure) => format!("{error}; {failure}"),
    }
}

pub fn device_acceptance(mappings: &Path, allow_no_iommu: bool) -> Result<Judged, String> {
    let lock = owner_lock(mappings)?;
    let Recorded {
        instance,
        boot,
        nvme,
    } = recorded(&lock)?;
    let allowed = [pci_address(&nvme.bdf).ok_or("the volume's PCI address")?];
    let core = current_cpu().ok_or("the current CPU")?;
    let provenance = Provenance {
        instance: &instance,
        boot: &boot,
        own: drawn(os_entropy)?,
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
        Err(error) => return Err(released(format!("SIGTERM: {error:?}"), arena)),
    };
    let registration = match ArenaRegistration::register(&env, &arena, DmaPolicy { allow_no_iommu })
    {
        Ok(registration) => registration,
        Err(error) => return Err(released(format!("registration: {error:?}"), arena)),
    };
    let host = Host::system();
    let mut out = std::io::stdout().lock();
    let stepped = step::<Spdk>(
        &host,
        &lock,
        registration,
        provenance,
        &nvme,
        limits,
        &mut out,
    )?;
    let finished = stepped.watchdog.as_ref().map(|watchdog| {
        env.finish(watchdog)
            .map_err(|error| format!("environment finish: {error:?}"))
            .and_then(|()| release(arena))
    });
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
    out: &mut dyn Write,
) -> Result<Stepped, String> {
    let refused = |printed| Stepped {
        judged: Judged::Refused,
        watchdog: None,
        printed,
    };
    let disk = match attach::<N>(host, lock, &mut registration, provenance.own, limits) {
        Ok(disk) => disk,
        Err(SpdkAttachError::Unsupplied(record)) => {
            let printed =
                moved(&record, nvme).and_then(|()| printed(out, &record.report(provenance)));
            return Ok(refused(printed));
        }
        Err(error) => {
            let printed = rebound(lock, nvme)
                .map_err(|changed| format!("{changed}; attach: {error}"))
                .and_then(|()| printed(out, &format_args!("kestrike-soak: attach: {error}")));
            return Ok(refused(printed));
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
    own: Pair,
    limits: ReservationLimits,
) -> Result<Inspected<'l, N>, SpdkAttachError> {
    attach_or_hold(registration, |registration| {
        SpdkDisk::<N>::inspect(host, lock, registration, SPDK, own, limits)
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

fn moved(record: &DeviceAcceptance, nvme: &NvmeBinding) -> Result<(), String> {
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

fn rebound(lock: &OwnerLock, nvme: &NvmeBinding) -> Result<(), String> {
    match lock.mappings() {
        Ok(mappings) if mappings.nvme.as_ref() == Some(nvme) => Ok(()),
        Ok(_) => Err("mappings: the binding differs from the checked read".to_owned()),
        Err(error) => Err(format!("mappings: {error:?}")),
    }
}

fn printed(out: &mut dyn Write, text: &dyn Display) -> Result<(), String> {
    writeln!(out, "{text}")
        .and_then(|()| out.flush())
        .map_err(|error| format!("standard output: {error}"))
}
