//! The device acceptance mode of `kestrike-soak`, which prints the bound device's acceptance record or attach refusal.
//! Acceptance mode limits device interaction to attachment, acceptance inspection, and shutdown (I3).

use std::fmt::Display;
use std::io::Write;
use std::path::Path;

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
    BufferArena, EngineBudget, LinuxPlatform, Native, OpenReason, Provenance, ReservationLimits,
    SpdkAttachError, SpdkDisk,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Judged {
    Accepted,
    Refused,
}

pub(super) struct Stepped {
    pub(super) judged: Judged,
    pub(super) watchdog: Option<Watchdog>,
    pub(super) printed: Result<(), String>,
}

const KEY: u64 = 1 << 32 | 1;

const DRAWS: usize = 4;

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

fn released(error: String, arena: BufferArena<LinuxPlatform>) -> String {
    match release(arena) {
        Ok(()) => error,
        Err(failure) => format!("{error}; {failure}"),
    }
}

/// When [`step`] returns a watchdog, `device_acceptance` uses it to finish the environment and releases the arena if `env.finish` succeeds.
///
/// # Errors
///
/// `device_acceptance` returns setup or [`step`] errors immediately. After [`step`] succeeds, it returns any output, environment finish, or arena release error. If both output and cleanup fail, it joins their messages with `; `, output first.
pub fn device_acceptance(mappings: &Path, allow_no_iommu: bool) -> Result<Judged, String> {
    let lock = owner_lock(mappings)?;
    let nvme = recorded(&lock)?;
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
        Err(error) => return Err(released(format!("environment: {error:?}"), arena)),
    };
    let _serving = Serving::installed();
    let registration = match ArenaRegistration::register(&env, &arena, DmaPolicy { allow_no_iommu })
    {
        Ok(registration) => registration,
        Err(error) => return Err(released(format!("registration: {error:?}"), arena)),
    };
    let host = Host::system();
    let mut out = std::io::stdout().lock();
    let stepped = step::<Spdk>(&host, &lock, registration, own, limits, &mut out)?;
    let finished = stepped.watchdog.map(|watchdog| {
        env.finish(&watchdog)
            .map_err(|error| format!("environment finish: {error:?}"))
            .and_then(|()| release(arena))
    });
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

/// `step` prints a record report for `Unsupplied` and prefixes other attach errors with `kestrike-soak: attach: `.
/// `step` calls `stop` after a successful attach even if writing the report fails.
///
/// # Errors
///
/// `step` returns `Err` if `lock.mappings()` or `stop` fails. If output and `stop` both fail, `step` joins their messages with `; `, output first.
pub(super) fn step<N: Native>(
    host: &Host,
    lock: &OwnerLock,
    mut registration: ArenaRegistration<'_>,
    own: Pair,
    limits: ReservationLimits,
    out: &mut dyn Write,
) -> Result<Stepped, String> {
    let mappings = lock
        .mappings()
        .map_err(|error| format!("mappings: {error:?}"))?;
    let provenance = Provenance {
        instance: &mappings.instance,
        boot: &mappings.boot,
        own,
    };
    let refused = |printed| Stepped {
        judged: Judged::Refused,
        watchdog: None,
        printed,
    };
    let disk = match attach::<N>(host, lock, &mut registration, own, limits) {
        Ok(disk) => disk,
        Err(SpdkAttachError::Unsupplied(record)) => {
            return Ok(refused(printed(out, &record.report(provenance))));
        }
        Err(error) => {
            let line = format!("kestrike-soak: attach: {}", OpenReason::Driver(error));
            return Ok(refused(printed(out, &line)));
        }
    };
    let record = disk.acceptance();
    let judged = if record.accepted() {
        Judged::Accepted
    } else {
        Judged::Refused
    };
    let printed = printed(out, &record.report(provenance));
    let watchdog = stop(disk, registration, SMOKE.patience).map_err(|error| match &printed {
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
) -> Result<SpdkDisk<'l, N>, SpdkAttachError> {
    attach_or_hold(registration, |registration| {
        SpdkDisk::<N>::attach_without_authority(host, lock, registration, SPDK, own, limits)
    })
}

fn printed(out: &mut dyn Write, text: &dyn Display) -> Result<(), String> {
    writeln!(out, "{text}")
        .and_then(|()| out.flush())
        .map_err(|error| format!("standard output: {error}"))
}
