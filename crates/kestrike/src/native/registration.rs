//! The shared arena registration guard, which owns the arena's device-facing
//! state for every device in the process.
//!
//! Register runs in this order and stops at the first failure: posture
//! selection, capacity checks, per-page IOVAs, DPDK external memory, SPDK
//! translations. [`map`](ArenaRegistration::map) runs once after a VFIO
//! device attaches, and [`verify`](ArenaRegistration::verify) checks every
//! backing page through SPDK and DPDK. Undo runs SPDK, then the container
//! mapping, then the external memory, each under the caller's watchdog.

use std::fmt;
use std::marker::PhantomData;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use super::dma::{DmaMode, DmaPolicy, DmaPort, DmaReport, NativeDma, OpenRoads, frames_held};
use super::env::{Environment, Registrations};
use super::named::Outside;
use super::pin::{PinError, PinStep};
use super::watchdog::Watchdog;
use crate::storage::{BufferArena, Platform, RegistrationHold};

/// A step of registration or undo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegistrationStep {
    /// The observed IOVA, IOMMU and VFIO modes admit no posture under the policy.
    Mode,
    /// The mode's step refused the host by FRAME-HELD: the posture is the
    /// no-IOMMU one, and the kernel may move a huge page by itself.
    Frames(OpenRoads),
    /// No external memseg list is free, or the lock limit cannot cover an IOMMU mapping.
    Capacity(Capacity),
    /// A backing page's physical address lookup fails, or its IOVA violates hugepage alignment.
    Address,
    /// In no-IOMMU mode, registration stops before frame lookup if the process's pin refuses the arena's range.
    Pin,
    /// In no-IOMMU mode on a held start, registration stops before frame lookup if the arena's range does not
    /// lie in a named file of the start's directory, the table of mappings does not read as far as the range,
    /// or the start's list does not take it.
    Outside(Outside),
    ExtmemRegister,
    SpdkRegister,
    /// `map` ran before, or the container refused the mapping.
    Map,
    /// The registration is not mapped, or a page's translation is short or wrong.
    Verify,
    /// A device attached to the registration has not proved its stop.
    DeviceStop,
    SpdkUnregister,
    Unmap,
    ExtmemUnregister,
    /// The teardown watchdog expired; the supervisor was asked to contain.
    Watchdog,
}

/// A failed step. `retained` reports that native state may remain that no
/// later call undoes, including state whose undo the watchdog cut short, so
/// the arena stays held for the life of the process. A `Map` or `Verify` failure is not retained: the
/// registration lives on and [`unregister`](ArenaRegistration::unregister)
/// still undoes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RegistrationError {
    pub step: RegistrationStep,
    /// The native error number, when the step was a native call.
    pub code: Option<i32>,
    /// The backing page the step failed on, when it is per page.
    pub page: Option<usize>,
    pub retained: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Capacity {
    NoFreeList,
    Memlock(Memlock),
    Both(Memlock),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Memlock {
    pub limit: u64,
    pub extent: usize,
}

impl RegistrationError {
    pub fn refusal(&self) -> String {
        let capacity = match self.step {
            RegistrationStep::Capacity(capacity) => capacity,
            RegistrationStep::Frames(roads) => return format!("Frames: {roads}"),
            RegistrationStep::Outside(outside) => return format!("Outside: {outside}"),
            _ => return format!("{self:?}"),
        };
        let list =
            "DPDK holds no free external memseg list for the arena; no input of this run frees one";
        let short = |Memlock { limit, extent }| {
            format!(
                "in IOMMU mode the memlock limit of {limit} bytes is below the arena's extent of {extent} bytes; raise the limit to at least {extent} bytes"
            )
        };
        let room =
            "beside it for the memory DPDK itself locks for the device, which no run has measured";
        match capacity {
            Capacity::NoFreeList => format!("Capacity: {list}, so escalate"),
            Capacity::Memlock(memlock) => {
                format!(
                    "Capacity: {} and run again, with room {room}",
                    short(memlock)
                )
            }
            Capacity::Both(memlock) => format!(
                "Capacity: {list}, so escalate; and {}, with room {room}, and do not run again while no list is free",
                short(memlock)
            ),
        }
    }
}

/// `RegistrationId` ties a lease and its stop proof to the registration that leased the device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RegistrationId(u64);

static NEXT_REGISTRATION: AtomicU64 = AtomicU64::new(0);

impl RegistrationId {
    fn next() -> Self {
        Self(NEXT_REGISTRATION.fetch_add(1, Ordering::Relaxed))
    }

    /// The identity scripted drivers and proofs share.
    #[cfg(test)]
    pub(crate) const SCRIPTED: Self = Self(u64::MAX);
}

/// `DeviceId` names one leased device: the registration that leased it and
/// the lease's number among that registration's leases, so no two leases
/// share one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DeviceId {
    registration: RegistrationId,
    lease: u64,
}

impl DeviceId {
    /// The registration that leased the device.
    pub(crate) fn registration(self) -> RegistrationId {
        self.registration
    }
}

/// A registration's readiness, shared with the drivers that read it: set by a passing
/// [`verify`](ArenaRegistration::verify) and cleared by a failed verify or recheck.
#[derive(Debug, Clone, Default)]
pub(crate) struct Readiness(Arc<AtomicBool>);

impl Readiness {
    /// Whether every page verified and no check since found one changed.
    pub(crate) fn get(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }

    fn set(&self, ready: bool) {
        self.0.store(ready, Ordering::Release);
    }

    /// Readiness that stays set, for scripted drivers with no registration.
    #[cfg(test)]
    pub(crate) fn verified() -> Self {
        Self(Arc::new(AtomicBool::new(true)))
    }
}

/// One device that can reach the arena through the registration, from
/// [`ArenaRegistration::device_attached`]. The device's driver keeps the
/// lease until it observes the device's stop and turns the lease into a
/// [`DeviceStopped`]; a lease dropped instead leaves the registration
/// unable to undo. The lease reads its registration's readiness, so a driver
/// that holds only the lease can refuse to let the device reach memory after
/// a failed verify or recheck.
#[must_use = "a dropped lease keeps the registration from ever undoing"]
#[derive(Debug)]
pub struct DeviceLease {
    device: DeviceId,
    ready: Readiness,
}

impl DeviceLease {
    /// The registration that leased the device.
    pub(crate) fn registration(&self) -> RegistrationId {
        self.device.registration()
    }

    /// The leased device, which its stop proof names too.
    pub(crate) fn device(&self) -> DeviceId {
        self.device
    }

    /// Whether the leasing registration is ready, as
    /// [`ArenaRegistration::is_ready`] reports it now.
    pub(crate) fn ready(&self) -> bool {
        self.ready.get()
    }

    /// The proof a driver hands back once it observed the device's stop.
    pub(crate) fn stopped(self) -> DeviceStopped {
        DeviceStopped(self.device, None)
    }

    /// The caller certifies that the driver completed every command it accepted during `tenure` and ended
    /// native calls for that tenure. [`ArenaRegistration::device_stopped`] compares `tenure` with the lease's own.
    pub(crate) fn drained(self, tenure: RangeTenure) -> DeviceStopped {
        DeviceStopped(self.device, Some(tenure))
    }
}

/// `range` is a range's index on its drive, and `tenure` is the number of that range's lend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RangeTenure {
    pub range: usize,
    pub tenure: u64,
}

/// Why a refused attach leaves its device attached with its lease counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kept {
    /// The device's stop stays unproven.
    Unproven,
    Undetached,
}

/// Proof that one leased device stopped and can no longer reach the arena.
/// Only [`DeviceLease`] creates one, and it names that lease's device. A proof from
/// [`DeviceLease::drained`] also names the tenure its maker observed drained.
#[derive(Debug)]
pub struct DeviceStopped(DeviceId, Option<RangeTenure>);

impl DeviceStopped {
    /// The device whose stop this proves.
    pub(crate) fn device(&self) -> DeviceId {
        self.0
    }

    #[cfg(test)]
    pub(crate) fn tenure(&self) -> Option<RangeTenure> {
        self.1
    }
}

/// Proof that one registration was undone; the devices it leased detach after it.
///
/// The proof keeps the registration's borrow of the [`Environment`] for `'a`.
/// A device detaches only against a proof, and its detach is a native call
/// on state the environment's memory holds, so the environment cannot finish
/// while a proof a detach may still be shown lives:
///
/// ```compile_fail,E0505
/// use kestrike::native::{ArenaRegistration, DmaPolicy, Environment, Watchdog};
/// use kestrike::storage::{BufferArena, LinuxPlatform};
///
/// fn finish_before_detach(
///     env: Environment,
///     arena: &BufferArena<LinuxPlatform>,
///     watchdog: &Watchdog,
/// ) {
///     let policy = DmaPolicy { allow_no_iommu: false };
///     let Ok(registration) = ArenaRegistration::register(&env, arena, policy) else {
///         return;
///     };
///     let Ok(undone) = registration.unregister(watchdog) else {
///         return;
///     };
///     let _ = env.finish(watchdog);
///     drop(undone);
/// }
/// ```
#[derive(Debug)]
pub struct Unregistered<'a>(RegistrationId, PhantomData<&'a Registrations>);

impl Unregistered<'_> {
    /// Whether this proof undid `registration`.
    pub(crate) fn undid(&self, registration: RegistrationId) -> bool {
        self.0 == registration
    }

    #[cfg(test)]
    pub(crate) fn scripted() -> Self {
        Self(RegistrationId::SCRIPTED, PhantomData)
    }
}

/// An undo that failed or was not attempted. Dropping it drops the guard,
/// but the arena's hold and the environment's count never end, so the arena
/// stays unreleasable and the environment unfinishable until the process ends.
pub struct Retained<'a> {
    pub error: RegistrationError,
    registration: Box<ArenaRegistration<'a>>,
}

impl fmt::Debug for Retained<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Retained")
            .field("error", &self.error)
            .field("registration", &self.registration)
            .finish()
    }
}

impl Retained<'_> {
    pub(crate) fn port_counted(&self) -> bool {
        self.registration.port_counted()
    }

    pub fn report(&self) -> DmaReport {
        self.registration.report()
    }
}

/// The arena's registration with DPDK and SPDK, and its IOMMU mapping.
///
/// The guard borrows the arena, so the arena cannot be released while it lives:
///
/// ```compile_fail,E0505
/// use kestrike::native::{ArenaRegistration, DmaPolicy, Environment};
/// use kestrike::storage::{BufferArena, LinuxPlatform};
///
/// fn release_while_registered(env: &Environment, arena: BufferArena<LinuxPlatform>) {
///     let policy = DmaPolicy { allow_no_iommu: false };
///     let registration = ArenaRegistration::register(env, &arena, policy);
///     let _ = arena.release();
///     drop(registration);
/// }
/// ```
///
/// It also borrows the [`Environment`], which therefore cannot finish while the guard lives.
///
/// Dropping the guard without a successful
/// [`unregister`](Self::unregister) keeps the arena's
/// [`RegistrationHold`], so release refuses at run time as well.
pub struct ArenaRegistration<'a> {
    id: RegistrationId,
    env: &'a Registrations,
    hold: RegistrationHold<'a>,
    port: Box<dyn DmaPort>,
    report: DmaReport,
    iovas: Vec<u64>,
    page_shift: u32,
    /// Whether this registration's own call pinned the arena's range.
    pinned: bool,
    mapped: bool,
    /// Whether every page's translation verified and no recheck since found one changed.
    verified: Readiness,
    /// Leased devices not yet proven stopped.
    devices: u32,
    /// Leases made, which numbers the next one; one per nanosecond takes about 584 years to reach `u64::MAX`.
    leases: u64,
    /// Each unreturned lease of [`range_attached`](Self::range_attached): its number and its tenure.
    ranges: Vec<(u64, RangeTenure)>,
    /// Why the latest refused attach keeps its device's lease counted.
    kept: Option<Kept>,
}

impl fmt::Debug for ArenaRegistration<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ArenaRegistration")
            .field("id", &self.id)
            .field("report", &self.report)
            .field("mapped", &self.mapped)
            .field("verified", &self.verified.get())
            .field("devices", &self.devices)
            .finish_non_exhaustive()
    }
}

/// Pages whose DPDK translations one `dpdk_translations` call of the check
/// gathers into a 1 KiB stack array; while those pages lie in one memseg
/// list, DPDK's list table is searched once per chunk.
pub(super) const CHECK_CHUNK: usize = 64;

fn error(
    step: RegistrationStep,
    code: Option<i32>,
    page: Option<usize>,
    retained: bool,
) -> RegistrationError {
    // A zero native code means the call recorded no error number.
    RegistrationError {
        step,
        code: code.filter(|&code| code != 0),
        page,
        retained,
    }
}

impl<'a> ArenaRegistration<'a> {
    /// Registers the whole arena with the initialized environment's DPDK and SPDK.
    ///
    /// # Errors
    ///
    /// The first failed step. A failure before external registration, or one
    /// whose cleanup succeeded, leaves the arena releasable; a failed cleanup
    /// is reported `retained` and keeps the arena held.
    pub fn register<P: Platform>(
        env: &'a Environment,
        arena: &'a BufferArena<P>,
        policy: DmaPolicy,
    ) -> Result<Self, RegistrationError> {
        let hold = arena.hold_registration();
        Self::register_with(env.registrations(), hold, policy, Box::new(NativeDma))
    }

    /// [`register`](Self::register) on a thread that holds the environment's [`Registrations`].
    ///
    /// # Safety
    ///
    /// Every other thread keeps DPDK's heap size fixed from this call until the registration's undo returns.
    /// Growing the DPDK heap to allocate queue pairs or port pools reads the external memory table without
    /// synchronizing with writes by registration and undo.
    ///
    /// # Errors
    ///
    /// As for [`register`](Self::register).
    pub unsafe fn register_in<P: Platform>(
        registrations: &'a Registrations,
        arena: &'a BufferArena<P>,
        policy: DmaPolicy,
    ) -> Result<Self, RegistrationError> {
        let hold = arena.hold_registration();
        Self::register_with(registrations, hold, policy, Box::new(NativeDma))
    }

    pub(crate) fn register_with(
        env: &'a Registrations,
        hold: RegistrationHold<'a>,
        policy: DmaPolicy,
        mut port: Box<dyn DmaPort>,
    ) -> Result<Self, RegistrationError> {
        let backing = hold.backing();
        let (base, extent, page) = (
            backing.base().as_ptr().addr(),
            backing.extent(),
            backing.hugepage().bytes(),
        );
        let iova_mode = port.iova_mode();
        let refuse = |hold: RegistrationHold<'a>, step, code, page| {
            hold.end();
            Err(error(step, code, page, false))
        };
        // An unreadable IOMMU class is no observation of either posture.
        let Some(guest_iommu) = port.guest_iommu() else {
            return refuse(hold, RegistrationStep::Mode, None, None);
        };
        let vfio_no_iommu = port.vfio_no_iommu();
        let Some(mode) = DmaMode::select(iova_mode, guest_iommu, vfio_no_iommu, policy) else {
            return refuse(hold, RegistrationStep::Mode, None, None);
        };
        if let Err(roads) = frames_held(&*port, Some(guest_iommu), vfio_no_iommu) {
            return refuse(hold, RegistrationStep::Frames(roads), None, None);
        }
        let limit = port.memlock_limit();
        let lockable = u64::try_from(extent).is_ok_and(|extent| limit >= extent);
        let short = (mode == DmaMode::Iommu && !lockable).then_some(Memlock { limit, extent });
        // Another thread can claim the last free memseg list after the table guard drops; `extmem_register`
        // returns an error if the table remains full.
        let free = {
            let _table = env.table();
            port.free_memseg_lists()
        };
        let capacity = match (free == 0, short) {
            (false, None) => None,
            (true, None) => Some(Capacity::NoFreeList),
            (false, Some(memlock)) => Some(Capacity::Memlock(memlock)),
            (true, Some(memlock)) => Some(Capacity::Both(memlock)),
        };
        if let Some(capacity) = capacity {
            return refuse(hold, RegistrationStep::Capacity(capacity), None, None);
        }
        let pages = extent / page;
        // Whether this call pinned the arena's range: a range that stood in the table is another holder's, as a start's or a live registration's, and stays.
        let mut pinned = false;
        let (iovas, physical_pages): (Vec<u64>, usize) = match mode {
            DmaMode::Iommu => (
                (0..pages)
                    .map(|index| (base + index * page) as u64)
                    .collect(),
                0,
            ),
            DmaMode::NoIommu => {
                // A frame is the page's device address only while the pin holds the page there.
                match port.pin(base, extent) {
                    Ok(own) => pinned = own,
                    Err(PinError {
                        step: PinStep::Outside(outside),
                        ..
                    }) => {
                        let step = RegistrationStep::Outside(outside);
                        return refuse(hold, step, None, None);
                    }
                    Err(refused) => {
                        return refuse(hold, RegistrationStep::Pin, Some(refused.code), None);
                    }
                }
                match port.physical_addresses(base, page, pages) {
                    Ok(addresses) => {
                        let found = addresses.len();
                        (addresses, found)
                    }
                    Err(index) => {
                        if pinned {
                            port.unpin(base, extent);
                        }
                        return refuse(hold, RegistrationStep::Address, None, Some(index));
                    }
                }
            }
        };
        // A refusal behind this call's own pin gives the range back: no device was given a frame of it.
        let unpinned = |port: &mut Box<dyn DmaPort>| {
            if pinned {
                port.unpin(base, extent);
            }
        };
        if let Some(index) = iovas
            .iter()
            .position(|iova| !iova.is_multiple_of(page as u64))
        {
            unpinned(&mut port);
            return refuse(hold, RegistrationStep::Address, None, Some(index));
        }
        let mut table = env.table();
        // SAFETY: the populated hugepage backing stays mapped while `hold` is
        // outstanding, and a hold that never ends keeps it mapped for the
        // process's life; `iovas` has one IOVA per backing page.
        if let Err(code) = unsafe { port.extmem_register(base, extent, &iovas, page) } {
            unpinned(&mut port);
            return refuse(hold, RegistrationStep::ExtmemRegister, Some(code), None);
        }
        // From here native state may outlive a failure, so the environment counts it.
        table.registered();
        // SAFETY: as above, and DPDK now holds the range as external memory.
        if let Err(code) = unsafe { port.spdk_register(base, extent) } {
            let spdk_undone = code == libc::EBUSY || port.spdk_unregister(base, extent).is_ok();
            if spdk_undone && port.extmem_unregister(base, extent).is_ok() {
                table.unregistered();
                unpinned(&mut port);
                return refuse(hold, RegistrationStep::SpdkRegister, Some(code), None);
            }
            return Err(error(
                RegistrationStep::SpdkRegister,
                Some(code),
                None,
                true,
            ));
        }
        drop(table);
        let report = DmaReport {
            iova_mode,
            guest_iommu,
            vfio_no_iommu,
            mode,
            extent,
            page_size: page,
            mappings: 0,
            verified_pages: 0,
            physical_pages,
            translated_bytes: 0,
        };
        Ok(Self {
            id: RegistrationId::next(),
            env,
            hold,
            port,
            report,
            iovas,
            page_shift: page.trailing_zeros(),
            pinned,
            mapped: false,
            verified: Readiness::default(),
            devices: 0,
            leases: 0,
            ranges: Vec::new(),
            kept: None,
        })
    }

    /// The arena backing's base address and extent in bytes.
    pub(crate) fn range(&self) -> (usize, usize) {
        let backing = self.hold.backing();
        (backing.base().as_ptr().addr(), backing.extent())
    }

    /// Establishes the arena's device mapping once, after the VFIO devices
    /// attach to the default container: one checked container mapping in
    /// IOMMU mode, none in no-IOMMU mode.
    ///
    /// # Errors
    ///
    /// `Map` when the registration was mapped before or the container refused.
    pub fn map(&mut self) -> Result<(), RegistrationError> {
        if self.mapped {
            return Err(error(RegistrationStep::Map, None, None, false));
        }
        if self.report.mode == DmaMode::Iommu {
            let (base, extent) = self.range();
            // SAFETY: the range is registered with DPDK and SPDK and the hold keeps it live until unmap.
            unsafe { self.port.container_map(base, base as u64, extent) }
                .map_err(|code| error(RegistrationStep::Map, Some(code), None, false))?;
            self.report.mappings = 1;
        }
        self.mapped = true;
        Ok(())
    }

    /// Checks every backing page: SPDK must translate the whole page to its
    /// IOVA and DPDK must report the same IOVA. Software translations do not
    /// prove a device mapping, so verify requires a successful [`map`](Self::map).
    ///
    /// # Errors
    ///
    /// `Verify` for an unmapped registration, or naming the first page whose translation is missing, short or wrong.
    /// A failed check invalidates any previous verification and resets `report.verified_pages` and `report.translated_bytes` to zero.
    pub fn verify(&mut self) -> Result<DmaReport, RegistrationError> {
        if !self.mapped {
            return Err(error(RegistrationStep::Verify, None, None, false));
        }
        self.report.translated_bytes = self.check().inspect_err(|_| {
            self.verified.set(false);
            self.report.verified_pages = 0;
            self.report.translated_bytes = 0;
        })?;
        self.report.verified_pages = self.iovas.len();
        self.verified.set(true);
        Ok(self.report)
    }

    /// Repeats [`verify`](Self::verify)'s check of every page on a verified
    /// registration, which a device restart runs before its queues name arena
    /// memory again.
    ///
    /// # Errors
    ///
    /// `Verify` for an unverified registration, or naming the first page whose translation changed; the registration is then unverified, so pools, ports, IOVA lookups and the arena commands of every driver holding its `readiness` refuse until a later [`verify`](Self::verify) passes.
    pub fn recheck(&self) -> Result<(), RegistrationError> {
        if !self.verified.get() {
            return Err(error(RegistrationStep::Verify, None, None, false));
        }
        self.check()
            .map(drop)
            .inspect_err(|_| self.verified.set(false))
    }

    /// The bytes SPDK translated, the sum of the lengths it returned, once
    /// each page translates to its IOVA over the whole page and DPDK reports
    /// the same IOVA. SPDK answers once per run of pages whose IOVAs continue
    /// one another page by page: the run's pages its translation covers whole
    /// from the run's IOVA pass, and the first page past them is the first
    /// whose own translation is missing, short or wrong. DPDK answers for up
    /// to [`CHECK_CHUNK`] pages at a time, up to the first page SPDK refused,
    /// so the page an error names is the lowest that fails either check.
    fn check(&self) -> Result<usize, RegistrationError> {
        let (base, page, shift) = (self.range().0, self.report.page_size, self.page_shift);
        let iovas = &self.iovas[..];
        let fail = |index| Err(error(RegistrationStep::Verify, None, Some(index), false));
        let _table = self.env.table();
        let (mut translated, mut start, mut refused) = (0, 0, None);
        while start < iovas.len() {
            let (expected, mut end) = (iovas[start], start + 1);
            while end < iovas.len() && iovas[end] == iovas[end - 1].wrapping_add(page as u64) {
                end += 1;
            }
            let run = end - start;
            let covered = match self
                .port
                .spdk_translate(base + (start << shift), run << shift)
            {
                Some((iova, len)) if iova == expected => {
                    translated += len;
                    len >> shift
                }
                _ => 0,
            };
            if covered < run {
                refused = Some(start + covered);
                break;
            }
            start = end;
        }
        let mut dpdk = [None; CHECK_CHUNK];
        let checked = &iovas[..refused.unwrap_or(iovas.len())];
        for (chunk, expected) in checked.chunks(CHECK_CHUNK).enumerate() {
            let (first, dpdk) = (chunk * CHECK_CHUNK, &mut dpdk[..expected.len()]);
            self.port
                .dpdk_translations(base + (first << shift), page, dpdk);
            let mut pairs = expected.iter().zip(dpdk.iter());
            if let Some(at) = pairs.position(|(&iova, &native)| native != Some(iova)) {
                return fail(first + at);
            }
        }
        refused.map_or(Ok(translated), fail)
    }

    /// The identity leases and proofs of this registration carry.
    pub(crate) fn id(&self) -> RegistrationId {
        self.id
    }

    /// Counts leased devices awaiting proof of their stop. An SPDK attach leases its device before it configures the
    /// controller, and the device stays counted when that attach refuses or unwinds with the controller still
    /// attached; a refused attach whose rollback detach returned zero returns the lease.
    pub(crate) fn devices(&self) -> u32 {
        self.devices
    }

    pub(crate) fn port_counted(&self) -> bool {
        self.devices as usize > self.ranges.len()
    }

    pub(crate) fn range_leased(&self) -> bool {
        !self.ranges.is_empty()
    }

    /// Whether every page verified, the precondition for any arena command or descriptor.
    pub fn is_ready(&self) -> bool {
        self.verified.get()
    }

    /// A handle that reads [`is_ready`](Self::is_ready) for as long as it lives, so a driver that installed arena
    /// bounds while the registration was ready refuses arena commands once a check revokes readiness.
    pub(crate) fn readiness(&self) -> Readiness {
        self.verified.clone()
    }

    pub fn report(&self) -> DmaReport {
        self.report
    }

    /// The device-facing address of the `len` bytes at `va`, from the
    /// registration's explicit per-page IOVAs, when the registration verified
    /// every page and the range lies inside one backing page of the arena.
    pub fn iova(&self, va: usize, len: usize) -> Option<u64> {
        let (base, extent) = self.range();
        let shift = self.page_shift;
        let offset = va.checked_sub(base)?;
        let end = offset.checked_add(len)?;
        let ok = self.verified.get()
            && len > 0
            && end <= extent
            && offset >> shift == (end - 1) >> shift;
        ok.then(|| self.iovas[offset >> shift] + (offset & ((1 << shift) - 1)) as u64)
    }

    /// Each buffer's offset from its address to the IOVA [`iova`](Self::iova)
    /// returns for the whole buffer.
    ///
    /// A buffer yields `None` when it starts below the arena or at or past its
    /// extent, crosses a backing-page boundary or the extent, has zero length,
    /// or the registration is unverified. The buffers inside one backing page
    /// share that page's offset, so the table fills one run per page.
    pub(crate) fn offsets(&self, span: usize, len: usize, count: usize) -> Box<[Option<u64>]> {
        let (base, extent) = self.range();
        let shift = self.page_shift;
        let ready = self.verified.get() && len > 0;
        let mut offsets = Vec::with_capacity(count);
        while offsets.len() < count {
            let va = span + offsets.len() * len;
            let Some(offset) = va.checked_sub(base).filter(|&at| ready && at < extent) else {
                offsets.push(None);
                continue;
            };
            let page = offset >> shift;
            let end = ((page + 1) << shift).min(extent);
            let run = ((end - offset) / len).min(count - offsets.len());
            if run == 0 {
                offsets.push(None);
                continue;
            }
            let to_device = self.iovas[page].wrapping_sub((base + (page << shift)) as u64);
            offsets.resize(offsets.len() + run, Some(to_device));
        }
        offsets.into_boxed_slice()
    }

    /// Leases one device that can reach the arena through this registration;
    /// undo waits for every lease to come back as a [`DeviceStopped`].
    pub fn device_attached(&mut self) -> DeviceLease {
        let count = self.devices.checked_add(1);
        self.devices = count
            .unwrap_or_else(|| unreachable!("devices are bounded by the process's PCI devices"));
        let lease = self.leases;
        self.leases = lease + 1;
        DeviceLease {
            device: DeviceId {
                registration: self.id,
                lease,
            },
            ready: self.verified.clone(),
        }
    }

    /// Leases the device to the driver of `tenure`. [`device_stopped`](Self::device_stopped) retires the
    /// lease only when its [`DeviceStopped`] proof names `tenure`.
    pub fn range_attached(&mut self, tenure: RangeTenure) -> DeviceLease {
        let lease = self.device_attached();
        self.ranges.push((lease.device.lease, tenure));
        lease
    }

    /// Retires one leased device whose driver proved its stop.
    ///
    /// # Errors
    ///
    /// The method returns `DeviceStop` if the proof names another registration, or if its optional tenure
    /// differs from the tenure [`range_attached`](Self::range_attached) recorded for the lease. The lease
    /// stays counted.
    pub fn device_stopped(&mut self, stopped: DeviceStopped) -> Result<(), RegistrationError> {
        let DeviceStopped(device, named) = stopped;
        let leased = (self.ranges.iter()).position(|&(lease, _)| lease == device.lease);
        if device.registration != self.id || named != leased.map(|at| self.ranges[at].1) {
            return Err(error(RegistrationStep::DeviceStop, None, None, false));
        }
        leased.map(|at| self.ranges.swap_remove(at));
        self.devices = self.devices.saturating_sub(1);
        Ok(())
    }

    pub(crate) fn device_kept(&mut self, lease: DeviceLease, why: Kept) {
        drop(lease);
        self.kept = Some(why);
    }

    /// The reason the most recent [`device_kept`](Self::device_kept) call recorded, or `None` before the first
    /// call.
    pub(crate) fn kept(&self) -> Option<Kept> {
        self.kept
    }

    /// Undoes the registration: SPDK first, while DPDK's external memory
    /// exists, then the container mapping, while the devices remain
    /// attached, then the external memory. Each step runs only while
    /// `watchdog` has not expired.
    ///
    /// # Errors
    ///
    /// [`Retained`] when a device has not proved its stop, a step fails, or
    /// the watchdog expired; the arena stays held.
    pub fn unregister(self, watchdog: &Watchdog) -> Result<Unregistered<'a>, Retained<'a>> {
        self.unregister_within(watchdog, || {})
    }

    /// Before each native undo step, `undo` runs `gate` and then checks `watchdog.due()`. If `gate` parks
    /// the caller, the parked frame retains the registration with its remaining undo steps.
    ///
    /// # Errors
    ///
    /// See [`unregister`](Self::unregister) for the conditions that return [`Retained`].
    pub(crate) fn unregister_within(
        mut self,
        watchdog: &Watchdog,
        gate: impl Fn(),
    ) -> Result<Unregistered<'a>, Retained<'a>> {
        if let Err((step, code)) = self.undo(watchdog, gate) {
            return Err(Retained {
                error: error(step, code, None, true),
                registration: Box::new(self),
            });
        }
        // Every leased device proved its stop ahead of the undo, so the arena's frames are no device's address any more, and the pin this registration made ends.
        if self.pinned {
            let (base, extent) = self.range();
            self.port.unpin(base, extent);
        }
        self.hold.end();
        Ok(Unregistered(self.id, PhantomData))
    }

    fn undo(
        &mut self,
        watchdog: &Watchdog,
        gate: impl Fn(),
    ) -> Result<(), (RegistrationStep, Option<i32>)> {
        let (base, extent) = self.range();
        let alive = || {
            if watchdog.due() {
                Err((RegistrationStep::Watchdog, None))
            } else {
                Ok(())
            }
        };
        if self.devices > 0 {
            return Err((RegistrationStep::DeviceStop, None));
        }
        gate();
        {
            let _table = self.env.table();
            alive()?;
            self.port
                .spdk_unregister(base, extent)
                .map_err(|code| (RegistrationStep::SpdkUnregister, Some(code)))?;
        }
        if self.mapped && self.report.mode == DmaMode::Iommu {
            gate();
            alive()?;
            self.port
                .container_unmap(base, base as u64, extent)
                .map_err(|code| (RegistrationStep::Unmap, Some(code)))?;
            self.report.mappings = 0;
        }
        gate();
        let mut table = self.env.table();
        alive()?;
        self.port
            .extmem_unregister(base, extent)
            .map_err(|code| (RegistrationStep::ExtmemUnregister, Some(code)))?;
        alive()?;
        table.unregistered();
        Ok(())
    }
}
