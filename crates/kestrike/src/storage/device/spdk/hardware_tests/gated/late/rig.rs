//! The rig of a gated tenure whose driver takes its I/O timeout from a variable, and the adapter that hands the
//! cache a driver that counts its late terminals.
//!
//! Invariants:
//!
//! - TIMEOUT-ALONE: [`Rig`] hands the bind step the configuration the cell's `requested` gives for the rig's depth
//!   with the I/O timeout replaced. It copies no member of that configuration.
//! - STANDING-ORDER: `Rig::started` makes the calls of the cell's own start in their order, and stops a driver it
//!   cannot hand out through the cell's own stop.

use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use super::super::super::super::disk::{SpdkAttachError, SpdkConfig, SpdkDisk};
use super::super::super::Unreachable;
use super::super::super::cell::binding::{Host, OwnerLock, attach};
use super::super::super::cell::cap::Capped;
use super::super::super::cell::device::{Spdk, limits, no_iommu_allowed, noted, requested};
use super::super::super::cell::owner::{CellRig, Cut, Refused, variant};
use super::super::super::cell::shape::Planner;
use super::super::owner::{Direct, Inside, boot_ticks};
use super::count::{Counts, Micros, Timed};
use crate::bind::FreshRecords;
use crate::failover::evidence::Pair;
use crate::native::{ArenaRegistration, DmaPolicy, Environment, RegistrationError, Watchdog};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::warm_cycle::{Captured, Patience, RigVolume};
use crate::storage::{
    BufferArena, Disk, IO_UNIT, PoolKind, ReadEvent, ReservationLimits, ServingAuthority, Storage,
};

/// The watchdog of a registration's undo behind a refused bind, as long as the cell's own.
const TEARDOWN: Duration = Duration::from_secs(30);

/// The rig of a gated tenure whose driver takes its I/O timeout from [`super::count::TIMEOUT`]. It holds the
/// cell's rig over the bound volume and answers through it, with two exceptions. The driver's start is its own
/// ([`Rig::started`]), which the gated tenure takes through [`CellRig::driver`]. And an attach of the cell's own
/// owner is refused as `late-rig`, so the warm cycle's `attach` panics: the cell's rig would start that owner's
/// driver with its own timeout.
pub(crate) struct Rig<'a, 'l> {
    pub(crate) spdk: Spdk<'a, 'l>,
    timeout_io_us: u64,
}

impl<'a, 'l> Rig<'a, 'l> {
    pub(crate) fn over(spdk: Spdk<'a, 'l>, timeout_io_us: u64) -> Self {
        Self {
            spdk,
            timeout_io_us,
        }
    }

    /// The configuration of the rig's driver: the one the cell's rig requests for its depth, with the I/O timeout
    /// of this rig in the place of its own.
    pub(crate) fn config(&self) -> SpdkConfig {
        SpdkConfig {
            timeout_io_us: self.timeout_io_us,
            ..requested(self.spdk.depth)
        }
    }

    /// `started` starts a driver as the cell's rig starts the gated tenure's: it registers the arena, binds under
    /// the rig's pair and limits with [`Rig::config`], maps and verifies the registration, enables reservations,
    /// reads the canary and caps the driver at the rig's bytes. A driver it cannot hand out is stopped by
    /// [`Rig::halted`].
    pub(crate) fn started(
        &mut self,
        register: impl FnOnce(
            &'a Environment,
            &'a BufferArena<TestPlatform>,
            DmaPolicy,
        ) -> Result<ArenaRegistration<'a>, RegistrationError>,
        bind: impl FnOnce(
            &Host,
            &'l OwnerLock,
            &mut ArenaRegistration<'a>,
            SpdkConfig,
            Pair,
            ReservationLimits,
        ) -> Result<SpdkDisk<'l>, SpdkAttachError>,
    ) -> Result<Capped<SpdkDisk<'l>>, Refused> {
        let (config, pair) = (self.config(), self.spdk.pair);
        let rig = &mut self.spdk;
        let policy = DmaPolicy {
            allow_no_iommu: no_iommu_allowed(),
        };
        let limits = rig.limits.map_or_else(limits, Ok)?;
        let mut registration = register(rig.env, rig.arena, policy)
            .inspect_err(|error| noted("register", error))
            .inspect_err(|error| rig.unstopped |= error.retained)
            .map_err(|_| Refused::new("registration"))?;
        let attached = bind(&rig.host, rig.lock, &mut registration, config, pair, limits);
        let mut disk = match attached {
            Ok(disk) => disk,
            Err(error) => {
                noted("attach", &error);
                let undone = (Watchdog::arm(TEARDOWN, Arc::new(Unreachable)).ok())
                    .and_then(|watchdog| registration.unregister(&watchdog).ok());
                rig.unstopped |= undone.is_none();
                return Err(Refused::new(variant(&error)));
            }
        };
        let mapped = (registration.map())
            .inspect_err(|error| noted("map", error))
            .map_err(|_| "registration");
        let ready = mapped
            .and_then(|()| {
                (registration.verify())
                    .inspect_err(|error| noted("verify", error))
                    .map_err(|_| "registration")
            })
            .and_then(|report| {
                rig.started.push(report);
                disk.enable_reservations(&registration)
                    .inspect_err(|error| noted("reservations", error))
                    .map_err(|_| "reservations")
            })
            .and_then(|()| {
                let canary = (rig.arena.acquire(PoolKind::ReadResponse))
                    .inspect_err(|error| noted("canary", error))
                    .map_err(|_| "canary")?;
                disk.canary(&registration, canary, Duration::from_secs(5))
                    .map(drop)
                    .inspect_err(|error| noted("canary", error))
                    .map_err(|_| "canary")
            });
        rig.registration = Some(registration);
        let refusal = match ready {
            Ok(()) => match Capped::new(disk, rig.bytes) {
                Ok(capped) => return Ok(capped),
                Err((error, inner)) => {
                    disk = inner;
                    variant(&error)
                }
            },
            Err(word) => word.to_owned(),
        };
        self.halted(disk);
        Err(Refused::new(refusal))
    }

    /// `halted` stops a started driver that `started` cannot hand out. The cell's stop takes a capped driver, so
    /// the driver is capped at its device's whole units; the stop marks the rig where it fails. A device that
    /// reports no whole unit is held for the life of the process, and the rig reads unstopped.
    fn halted(&mut self, disk: SpdkDisk<'l>) {
        let capacity = disk.geometry().capacity;
        match Capped::new(disk, capacity - capacity % IO_UNIT as u64) {
            Ok(capped) => drop(self.spdk.stop_driver(capped)),
            Err((_, disk)) => {
                self.spdk.unstopped = true;
                self.spdk.contain(disk);
            }
        }
    }
}

impl<'a, 'l> crate::storage::warm_cycle::Rig<'a> for Rig<'a, 'l> {
    type Disk = Capped<SpdkDisk<'l>>;

    const PATIENCE: Patience = <Spdk<'a, 'l> as crate::storage::warm_cycle::Rig<'a>>::PATIENCE;

    fn attach<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> RigVolume<'s, 'a, Self::Disk> {
        self.try_attach(storage, authority).expect("attach")
    }

    fn step(&mut self, volume: &mut RigVolume<'_, 'a, Self::Disk>, out: &mut Vec<ReadEvent<'a>>) {
        self.spdk.step(volume, out);
    }

    fn read_failure(&self) -> Option<String> {
        self.spdk.read_failure()
    }

    fn fault(&mut self, volume: RigVolume<'_, 'a, Self::Disk>, captured: Captured) {
        self.spdk.fault(volume, captured);
    }

    fn close(&mut self, volume: RigVolume<'_, 'a, Self::Disk>) {
        self.spdk.close(volume);
    }
}

impl<'a, 'l> CellRig<'a> for Rig<'a, 'l> {
    fn arena(&self) -> &'a BufferArena<TestPlatform> {
        self.spdk.arena()
    }

    fn serial(&self) -> &str {
        self.spdk.serial()
    }

    fn cap(&self) -> u64 {
        self.spdk.cap()
    }

    fn scope(&self) -> (&str, u64) {
        self.spdk.scope()
    }

    fn planner(&self) -> Planner {
        self.spdk.planner()
    }

    fn authority(&mut self) -> Result<ServingAuthority, Refused> {
        self.spdk.authority()
    }

    fn records(&mut self) -> Option<&mut super::super::super::cell::binding::Records> {
        self.spdk.records()
    }

    /// The rig starts a driver for the gated tenure alone, which takes it through [`CellRig::driver`]: an attach
    /// of the cell's own owner is refused, since the cell's rig would start that driver with its own timeout.
    fn try_attach<'s>(
        &mut self,
        _: &'s Storage<TestPlatform>,
        _: ServingAuthority,
    ) -> Result<RigVolume<'s, 'a, Self::Disk>, Refused> {
        Err(Refused::new("late-rig"))
    }

    fn device_dir(&self) -> Result<&Path, Refused> {
        self.spdk.device_dir()
    }

    fn driver(&mut self) -> Result<Self::Disk, Refused> {
        self.started(ArenaRegistration::register, attach)
    }

    fn service(&mut self) {
        self.spdk.service();
    }

    fn stop_driver(&mut self, disk: Self::Disk) -> Result<(), Cut> {
        self.spdk.stop_driver(disk)
    }

    fn contain<T>(&mut self, held: T) {
        self.spdk.contain(held);
    }
}

/// The device rig's adapter reads the cell's rig inside a [`Rig`] as it reads that rig alone, and hands the
/// cache the driver that rig's adapter hands it.
impl<'a, 'l> Inside<'a, Rig<'a, 'l>> for Direct {
    type Inner = <Direct as Inside<'a, Spdk<'a, 'l>>>::Inner;

    fn limits(&self) -> ReservationLimits {
        Inside::<Spdk<'a, 'l>>::limits(self)
    }

    fn issued(&self, rig: &Rig<'a, 'l>, caller: Pair) -> Pair {
        Inside::<Spdk<'a, 'l>>::issued(self, &rig.spdk, caller)
    }

    fn binds(&self, rig: &Rig<'a, 'l>, local: &FreshRecords<'_>) -> Result<(), String> {
        Inside::<Spdk<'a, 'l>>::binds(self, &rig.spdk, local)
    }

    fn unproven(&self, rig: &Rig<'a, 'l>) -> bool {
        Inside::<Spdk<'a, 'l>>::unproven(self, &rig.spdk)
    }

    fn wrap(&mut self, capped: Capped<SpdkDisk<'l>>, pair: Pair) -> Capped<SpdkDisk<'l>> {
        Inside::<Spdk<'a, 'l>>::wrap(self, capped, pair)
    }

    fn unwrap(&mut self, disk: Capped<SpdkDisk<'l>>) -> Capped<SpdkDisk<'l>> {
        Inside::<Spdk<'a, 'l>>::unwrap(self, disk)
    }
}

/// `Kept` is the adapter of a tenure that keeps the counts: it hands the cache the driver its inner adapter
/// makes, inside a [`Timed`], and answers every other call through that adapter.
pub(crate) struct Kept<W, D> {
    inside: W,
    clock: Micros,
    reports: fn(&mut D) -> u64,
    counts: Rc<Counts>,
}

impl<W, D> Kept<W, D> {
    /// The adapter over `inside` whose drivers count on `clock` into `counts`, against the timeout those hold,
    /// and read their own count of timeout reports through `reports`.
    ///
    /// # Safety
    ///
    /// `reports` meets the contract of [`Timed::over`]: it only reads the driver's count and leaves the
    /// driver's queue and stop state as they stand, also where it unwinds.
    pub(crate) unsafe fn over(
        inside: W,
        clock: Micros,
        reports: fn(&mut D) -> u64,
        counts: Rc<Counts>,
    ) -> Self {
        Self {
            inside,
            clock,
            reports,
            counts,
        }
    }
}

/// The boot clock in microseconds, the clock of the owner's turns: a tenure's [`Timed`] reads its commands on it.
pub(crate) fn boot_micros() -> Micros {
    Rc::new(|| boot_ticks().map(|ticks| ticks / 1_000))
}

/// The adapter of the device rig that keeps the counts: its drivers read the SPDK driver's own count of timeout
/// reports and the boot clock.
pub(crate) fn kept<'l>(direct: Direct, counts: Rc<Counts>) -> Kept<Direct, SpdkDisk<'l>> {
    // SAFETY: `SpdkDisk::timeouts` copies two counters of the driver's staging and changes nothing of its queue.
    unsafe { Kept::over(direct, boot_micros(), |disk| disk.timeouts().0, counts) }
}

impl<'a, R, W> Inside<'a, R> for Kept<W, W::Inner>
where
    R: CellRig<'a>,
    W: Inside<'a, R>,
{
    type Inner = Timed<W::Inner>;

    fn limits(&self) -> ReservationLimits {
        self.inside.limits()
    }

    fn issued(&self, rig: &R, caller: Pair) -> Pair {
        self.inside.issued(rig, caller)
    }

    fn binds(&self, rig: &R, local: &FreshRecords<'_>) -> Result<(), String> {
        self.inside.binds(rig, local)
    }

    fn unproven(&self, rig: &R) -> bool {
        self.inside.unproven(rig)
    }

    fn wrap(&mut self, capped: R::Disk, pair: Pair) -> Capped<Timed<W::Inner>> {
        let capped = self.inside.wrap(capped, pair);
        let bytes = capped.geometry().capacity;
        // SAFETY: The caller of `Kept::over` vouched for `self.reports` under the contract of `Timed::over`.
        let timed = unsafe {
            Timed::over(
                capped.into_inner(),
                Rc::clone(&self.clock),
                self.reports,
                Rc::clone(&self.counts),
            )
        };
        Capped::new(timed, bytes).unwrap_or_else(|_| panic!("the cap of a capped disk"))
    }

    fn unwrap(&mut self, disk: Capped<Timed<W::Inner>>) -> R::Disk {
        let bytes = disk.geometry().capacity;
        let capped = Capped::new(disk.into_inner().into_inner(), bytes)
            .unwrap_or_else(|_| panic!("the cap of a capped disk"));
        self.inside.unwrap(capped)
    }
}
