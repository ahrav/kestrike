//! The device acceptance mode of `kestrike-soak`, which prints the bound device's acceptance record or attach refusal.
//! Acceptance mode limits device interaction to attachment, acceptance inspection, and shutdown (I3).

use std::io::Write;
use std::path::Path;
use std::time::Duration;

use super::SMOKE;
use super::bound::{SPDK, arena, current_cpu, owner_lock, recorded, release};
use crate::bind::{Host, OwnerLock};
use crate::entropy::{EntropyError, os_entropy};
use crate::failover::evidence::Pair;
use crate::failover::identity::{Exhid, Key};
use crate::native::{ArenaRegistration, DmaPolicy, EnvConfig, Environment, Watchdog, pci_address};
use crate::net::serving::Serving;
use crate::storage::device::Spdk;
use crate::storage::device::connect::{attach_or_hold, stop};
use crate::storage::{
    EngineBudget, LinuxPlatform, Native, Provenance, ReservationLimits, SpdkAttachError, SpdkDisk,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Judged {
    Accepted,
    Refused,
}

const BOUND: Duration = Duration::from_secs(90);

const DRAWS: usize = 4;

pub(super) fn limits() -> Result<ReservationLimits, String> {
    ReservationLimits::new(2, 2, 10, 10).map_err(|error| format!("reservation limits: {error:?}"))
}

pub(super) fn drawn(
    mut fill: impl FnMut(&mut [u8; 16]) -> Result<(), EntropyError>,
) -> Result<Pair, String> {
    let key = Key::decode(1 << 32 | 1).map_err(|error| format!("key: {error:?}"))?;
    for _ in 0..DRAWS {
        let mut bytes = [0; 16];
        fill(&mut bytes).map_err(|error| format!("host identifier: {error:?}"))?;
        if let Ok(exhid) = Exhid::new(bytes) {
            return Ok(Pair { exhid, key });
        }
    }
    Err(format!("host identifier: {DRAWS} draws read zero"))
}

pub fn device_acceptance(mappings: &Path, allow_no_iommu: bool) -> Result<Judged, String> {
    let lock = owner_lock(mappings)?;
    let (recorded, nvme) = recorded(&lock)?;
    let allowed = [pci_address(&nvme.bdf).ok_or("the volume's PCI address")?];
    let core = current_cpu().ok_or("the current CPU")?;
    let own = drawn(os_entropy)?;
    let limits = limits()?;
    let arena = arena(LinuxPlatform, &mut EngineBudget::new(usize::MAX), limits)?;
    let env = match Environment::initialize(&EnvConfig {
        core,
        hugepage_dir: Path::new("/dev/hugepages"),
        allowed: &allowed,
    }) {
        Ok(env) => env,
        Err(error) => {
            let error = format!("environment: {error:?}");
            return Err(match release(arena) {
                Ok(()) => error,
                Err(failure) => format!("{error}; {failure}"),
            });
        }
    };
    let _signal = Serving::start(BOUND);
    let registration = ArenaRegistration::register(&env, &arena, DmaPolicy { allow_no_iommu })
        .map_err(|error| format!("registration: {error:?}"))?;
    let provenance = Provenance {
        instance: &recorded.instance,
        boot: &recorded.boot,
        own,
    };
    let host = Host::system();
    let mut out = std::io::stdout().lock();
    let (judged, watchdog) =
        step::<Spdk>(&host, &lock, registration, provenance, limits, &mut out)?;
    if let Some(watchdog) = watchdog {
        env.finish(&watchdog)
            .map_err(|error| format!("environment finish: {error:?}"))?;
        release(arena)?;
    }
    Ok(judged)
}

/// `step` prints a record report for `Unsupplied` and prefixes other attach errors with `kestrike-soak: attach: `.
///
/// # Errors
///
/// `step` returns output errors on every reporting path. After a successful attach, it attempts shutdown even when output fails; a `stop` error takes precedence.
pub(super) fn step<N: Native>(
    host: &Host,
    lock: &OwnerLock,
    mut registration: ArenaRegistration<'_>,
    provenance: Provenance<'_>,
    limits: ReservationLimits,
    out: &mut dyn Write,
) -> Result<(Judged, Option<Watchdog>), String> {
    let disk = match attach::<N>(host, lock, &mut registration, provenance.own, limits) {
        Ok(disk) => disk,
        Err(SpdkAttachError::Unsupplied(record)) => {
            printed(out, format_args!("{}", record.report(provenance)))?;
            return Ok((Judged::Refused, None));
        }
        Err(error) => {
            printed(out, format_args!("kestrike-soak: attach: {error}"))?;
            return Ok((Judged::Refused, None));
        }
    };
    let record = disk.acceptance();
    let judged = match record.accepted() {
        true => Judged::Accepted,
        false => Judged::Refused,
    };
    let written = printed(out, format_args!("{}", record.report(provenance)));
    let watchdog = stop(disk, registration, SMOKE.patience)?;
    written?;
    Ok((judged, Some(watchdog)))
}

pub(super) fn attach<'l, N: Native>(
    host: &Host,
    lock: &'l OwnerLock,
    registration: &mut ArenaRegistration<'_>,
    own: Pair,
    limits: ReservationLimits,
) -> Result<SpdkDisk<'l, N>, SpdkAttachError> {
    attach_or_hold(registration, |registration| {
        SpdkDisk::<N>::attach_without_authority(host, lock, registration, SPDK, own, limits)
    })
}

fn printed(out: &mut dyn Write, text: std::fmt::Arguments<'_>) -> Result<(), String> {
    writeln!(out, "{text}")
        .and_then(|()| out.flush())
        .map_err(|error| format!("standard output: {error}"))
}
