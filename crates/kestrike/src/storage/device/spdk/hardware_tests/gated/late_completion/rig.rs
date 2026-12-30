//! The start of a gated tenure whose driver takes its I/O timeout from a variable, and the adapter that hands the
//! cache a driver that counts its late terminals.
//!
//! Invariants:
//!
//! - TIMEOUT-ALONE: the late rig registers the driver's timeout report, at the start's timeout for I/O commands
//!   and at the standing 30 s for admin commands, where the standing rig registers none, and it changes nothing
//!   else of the start. [`Start`] hands the bind step the configuration the cell's `asked` gives for the rig's
//!   depth and lock, which asks no I/O timeout, with that timeout set. It copies no member of that
//!   configuration.
//! - STANDING-ORDER: `Start::started` makes the calls of the cell's own start under its gate medium in their
//!   order, and stops a driver it cannot hand out through the cell's own stop. As that start it sends no medium
//!   command: the driver refuses each read and write until the owner's fence passes the gate.
//! - SHARED-REACH-ALONE: the timeout reaches the cell's start of a device that both hosts reach. On a device that
//!   one host reaches the cache's own connect starts the driver, with no I/O timeout, so [`Start`] refuses that
//!   connect and no tenure that was given a timeout runs without it.

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use super::super::super::super::connect::attach_or_hold;
use super::super::super::super::disk::{SpdkAttachError, SpdkConfig, SpdkDisk};
use super::super::super::Unreachable;
use super::super::super::cell::binding::{Host, OwnerLock, attach};
use super::super::super::cell::cap::Capped;
use super::super::super::cell::device::{Spdk, asked, limits, no_iommu_allowed, noted};
use super::super::super::cell::owner::{CellRig, Refused, variant};
use super::super::owner::{Admitting, Attacher, Direct, Inside, Restarting, Stored, boot_ticks};
use super::count::{Counts, Micros, TIMEOUT, Timed};
use crate::bind::FreshRecords;
use crate::failover::evidence::Pair;
use crate::failover::records::Layout;
use crate::host::incarnation::Single;
use crate::native::{ArenaRegistration, DmaPolicy, Environment, RegistrationError, Watchdog};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{BufferArena, Disk, IO_UNIT, ReservationLimits};

/// The watchdog of a registration's undo behind a refused bind, as long as the cell's own.
const TEARDOWN: Duration = Duration::from_secs(30);

/// The adapter of a gated tenure whose driver takes its I/O timeout from [`super::count::TIMEOUT`]. The tenure
/// runs over the cell's rig, as every gated tenure does, and takes its driver through its adapter's
/// [`Inside::gated`]: this adapter holds the device rig's adapter and answers through it, with one exception.
/// The driver's start is its own ([`Start::started`]), which gives the bind step the timeout where the cell's
/// rig asks none.
pub(crate) struct Start {
    inner: Direct,
    timeout_io_us: u64,
}

impl Start {
    pub(crate) fn over(inner: Direct, timeout_io_us: u64) -> Self {
        Self {
            inner,
            timeout_io_us,
        }
    }

    /// The configuration of the start's driver: the one the cell's rig asks for `depth` under `lock`, which
    /// asks no I/O timeout, with the I/O timeout of this start set.
    pub(crate) fn config(&self, depth: u16, lock: &OwnerLock) -> SpdkConfig {
        SpdkConfig {
            timeout_io_us: Some(self.timeout_io_us),
            ..asked(depth, lock)
        }
    }

    /// `started` starts a driver of `rig` as the cell's rig starts the gated tenure's, under its gate medium: it
    /// registers the arena, binds under the rig's pair and limits with [`Start::config`], holding a controller
    /// that a refused bind left attached as the cell's start does, maps and verifies the registration, enables
    /// reservations and caps the driver at the rig's bytes. It reads no canary and sends no other medium command.
    /// A driver it cannot hand out is stopped by [`halted`].
    pub(crate) fn started<'a, 'l>(
        &self,
        rig: &mut Spdk<'a, 'l>,
        register: impl FnOnce(
            &'a Environment,
            &'a BufferArena<TestPlatform>,
            DmaPolicy,
        ) -> Result<ArenaRegistration<'a>, RegistrationError>,
        bind: impl FnOnce(
            &Host,
            &'l OwnerLock,
            &mut ArenaRegistration<'_>,
            SpdkConfig,
            Pair,
            ReservationLimits,
        ) -> Result<SpdkDisk<'l>, SpdkAttachError>,
    ) -> Result<Capped<SpdkDisk<'l>>, Refused> {
        let policy = DmaPolicy {
            allow_no_iommu: no_iommu_allowed(),
        };
        let limits = rig.limits.map_or_else(limits, Ok)?;
        let (config, pair) = (self.config(rig.depth, rig.lock), rig.pair);
        let mut registration = register(rig.env, rig.arena, policy)
            .inspect_err(|error| noted("register", error))
            .inspect_err(|error| rig.unstopped |= error.retained)
            .map_err(|_| Refused::new("registration"))?;
        let attached = attach_or_hold(&mut registration, |registration| {
            bind(&rig.host, rig.lock, registration, config, pair, limits)
        });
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
        halted(rig, disk);
        Err(Refused::new(refusal))
    }
}

/// `halted` stops a started driver that [`Start::started`] cannot hand out. The cell's stop takes a capped
/// driver, so the driver is capped at its device's whole units; the stop marks the rig where it fails. A device
/// that reports no whole unit is held for the life of the process, and the rig reads unstopped.
fn halted<'l>(rig: &mut Spdk<'_, 'l>, disk: SpdkDisk<'l>) {
    let capacity = disk.geometry().capacity;
    match Capped::new(disk, capacity - capacity % IO_UNIT as u64) {
        Ok(capped) => drop(rig.stop_driver(capped)),
        Err((_, disk)) => {
            rig.unstopped = true;
            rig.contain(disk);
        }
    }
}

/// The refusal of a start under a timeout on a device that one host reaches. The cache's own connect starts
/// that device's driver, from the configuration the cell asks for the device's kind, and takes no I/O timeout:
/// handed on, the start would run with none and count nothing.
fn single_reach() -> Refused {
    Refused {
        reason: Some(format!(
            "{TIMEOUT}: a single-reach start takes no I/O timeout: the cache's own connect starts its driver, \
             and the timeout reaches the cell's start alone"
        )),
        ..Refused::new("io-timeout")
    }
}

/// The adapter reads the cell's rig as the device rig's adapter reads it, and hands the cache the driver that
/// adapter hands it. The driver's start alone is its own, and so it refuses the two starts of a device that one
/// host reaches, which are the cache's ([`single_reach`]).
impl<'a, 'l> Inside<'a, Spdk<'a, 'l>> for Start {
    type Inner = <Direct as Inside<'a, Spdk<'a, 'l>>>::Inner;

    fn limits(&self) -> ReservationLimits {
        Inside::<Spdk<'a, 'l>>::limits(&self.inner)
    }

    fn issued(&self, rig: &Spdk<'a, 'l>, caller: Pair) -> Pair {
        self.inner.issued(rig, caller)
    }

    fn gated(&mut self, rig: &mut Spdk<'a, 'l>) -> Result<Capped<SpdkDisk<'l>>, Refused> {
        self.started(rig, ArenaRegistration::register, attach)
    }

    fn binds(&self, rig: &Spdk<'a, 'l>, local: &FreshRecords<'_>) -> Result<(), String> {
        self.inner.binds(rig, local)
    }

    fn unproven(&self, rig: &Spdk<'a, 'l>) -> bool {
        self.inner.unproven(rig)
    }

    fn wrap(&mut self, capped: Capped<SpdkDisk<'l>>, pair: Pair) -> Capped<SpdkDisk<'l>> {
        self.inner.wrap(capped, pair)
    }

    fn unwrap(&mut self, disk: Capped<SpdkDisk<'l>>) -> Capped<SpdkDisk<'l>> {
        self.inner.unwrap(disk)
    }

    fn single<'s>(
        &self,
        rig: &Spdk<'a, 'l>,
        local: &FreshRecords<'s>,
    ) -> Result<Option<Single<'s>>, String> {
        self.inner.single(rig, local)
    }

    fn fresh(
        &mut self,
        _: &mut Spdk<'a, 'l>,
        _: &FreshRecords<'_>,
        _: Admitting,
        _: &Stored,
    ) -> Result<(Capped<SpdkDisk<'l>>, Attacher), Refused> {
        Err(single_reach())
    }

    fn restart(
        &mut self,
        _: &mut Spdk<'a, 'l>,
        _: &FreshRecords<'_>,
        _: Restarting<'_>,
        _: &Stored,
    ) -> Result<(Capped<SpdkDisk<'l>>, Attacher), Refused> {
        Err(single_reach())
    }

    fn laid(&mut self, layout: &Layout) {
        Inside::<Spdk<'a, 'l>>::laid(&mut self.inner, layout);
    }
}

/// `Kept` is the adapter of a tenure that keeps the counts: it hands the cache the driver its inner adapter
/// makes, inside a [`Timed`], and answers every other call through that adapter.
pub(crate) struct Kept<W, D> {
    inner: W,
    clock: Micros,
    reports: fn(&mut D) -> u64,
    counts: Rc<Counts>,
}

impl<W, D> Kept<W, D> {
    /// The adapter over `inner` whose drivers count on `clock` into `counts`, against the timeout those hold,
    /// and read their own count of timeout reports through `reports`.
    ///
    /// # Safety
    ///
    /// `reports` meets the contract of [`Timed::over`]: it only reads the driver's count and leaves the
    /// driver's queue and stop state as they stand, also where it unwinds.
    pub(crate) unsafe fn over(
        inner: W,
        clock: Micros,
        reports: fn(&mut D) -> u64,
        counts: Rc<Counts>,
    ) -> Self {
        Self {
            inner,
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

/// The adapter of a tenure under a timeout that keeps the counts: its drivers read the SPDK driver's own count of
/// timeout reports and the boot clock.
pub(crate) fn kept<'l>(start: Start, counts: Rc<Counts>) -> Kept<Start, SpdkDisk<'l>> {
    // SAFETY: `SpdkDisk::timeouts` copies the driver's count of timeout reports and the last `(qpair, command
    // ID)` it reported out of the driver's staging, and the reader returns the count alone. The copy submits,
    // picks, services, admits and stops nothing and neither moves nor replaces the driver, so the driver's queue
    // and its stop state stand as they stood. Its one panic is for a driver whose slots are gone, and the slots
    // live until the driver detaches, which consumes the driver.
    unsafe { Kept::over(start, boot_micros(), |disk| disk.timeouts().0, counts) }
}

impl<'a, R, W> Inside<'a, R> for Kept<W, W::Inner>
where
    R: CellRig<'a>,
    W: Inside<'a, R>,
{
    type Inner = Timed<W::Inner>;

    fn limits(&self) -> ReservationLimits {
        self.inner.limits()
    }

    fn issued(&self, rig: &R, caller: Pair) -> Pair {
        self.inner.issued(rig, caller)
    }

    fn gated(&mut self, rig: &mut R) -> Result<R::Disk, Refused> {
        self.inner.gated(rig)
    }

    fn fresh(
        &mut self,
        rig: &mut R,
        local: &FreshRecords<'_>,
        admitted: Admitting,
        storage: &Stored,
    ) -> Result<(R::Disk, Attacher), Refused> {
        self.inner.fresh(rig, local, admitted, storage)
    }

    fn restart(
        &mut self,
        rig: &mut R,
        local: &FreshRecords<'_>,
        held: Restarting<'_>,
        storage: &Stored,
    ) -> Result<(R::Disk, Attacher), Refused> {
        self.inner.restart(rig, local, held, storage)
    }

    fn binds(&self, rig: &R, local: &FreshRecords<'_>) -> Result<(), String> {
        self.inner.binds(rig, local)
    }

    fn unproven(&self, rig: &R) -> bool {
        self.inner.unproven(rig)
    }

    fn wrap(&mut self, capped: R::Disk, pair: Pair) -> Capped<Timed<W::Inner>> {
        let capped = self.inner.wrap(capped, pair);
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
        self.inner.unwrap(capped)
    }

    fn single<'s>(&self, rig: &R, local: &FreshRecords<'s>) -> Result<Option<Single<'s>>, String> {
        self.inner.single(rig, local)
    }

    fn laid(&mut self, layout: &Layout) {
        self.inner.laid(layout);
    }
}
