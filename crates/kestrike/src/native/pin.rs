//! One io_uring instance pins the process's device memory through its
//! fixed-buffer table.
//!
//! On a host without an IOMMU, a device addresses each page by its physical
//! frame address. A contiguous allocation can cause the kernel to migrate an
//! unpinned huge page that occupies frames the allocation needs, and a soft
//! offline migrates the page it names. After migration, the device still
//! addresses the old frame. Registering a range as a fixed buffer takes a
//! long-term pin. Before pinning a page in a contiguous memory area, the
//! kernel migrates the page out of that area. The pinned page then keeps
//! its frame until its buffer leaves the table.
//!
//! Invariants owned by this module:
//!
//! - A frame reaches a device only behind its page's pin. The environment
//!   reads the posture ([`posture`]) ahead of its latch and refuses one it
//!   cannot read where it is allowed a device. On a posture in which a
//!   registration gives a device frames it calls [`install`] ahead of its
//!   initialization, which makes the ring and installs the linked EAL's
//!   page hold, so the EAL calls [`hold`] before reading a mapped page's
//!   frame address, at its start and whenever its heap grows, and calls
//!   [`released`] for a page it unmaps. The registration pins the
//!   arena's range through [`arena`] ahead of its read of the arena's
//!   frames, and ends that pin only where its own call made it. A start
//!   makes both ahead of its environment through [`begin`], so a pin that
//!   fails ends it before its devices are probed. The first hold the table
//!   refuses is kept ([`refused`]): the EAL fails that page's allocation
//!   and may go on with another, so the environment reads the kept name at
//!   its initialization's return and refuses by it ahead of every later
//!   step. The EAL decides when it frees a
//!   page: it unmaps the page and then calls [`released`], which takes the
//!   page out of the table. An unmap by itself ends no pin, so the pages of
//!   an EAL that was finalized stay pinned until [`end`].
//! - The table pins what the process maps: the arena's range and the pages
//!   the EAL maps. It has [`SLOTS`] slots of at most [`PIECE`] bytes each,
//!   and [`Pins::pin`] refuses a range that finds no free slot.
//! - The pin is the living process's. [`KernelRing`] holds the ring's
//!   descriptor, which the process hands to no other, so the kernel
//!   releases every pin when the process ends. [`end`] takes the EAL's page
//!   hold away, unregisters the table and closes the ring, and [`release`]
//!   takes one range out of the table. The EAL holds the two functions
//!   exactly while the ring stands.
//! - Who laid the ring ends it. [`install`] and [`begin`] tell their caller
//!   whether the call made the ring. The caller whose call made it calls
//!   [`end`], behind its devices' proven stop: an environment at its
//!   finish, a start ahead of its arena's release. A caller that met a
//!   standing ring leaves it to its maker.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{c_int, c_uint, c_void};
use std::fmt;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::sync::{Mutex, MutexGuard, PoisonError};

use spdk_sys as sys;

use super::dma::{DmaObserved, NativeDma};
use crate::bind::{Word, raw};

/// The slots of the ring's table: the kernel registers at most 16,384 fixed
/// buffers with one ring.
pub(crate) const SLOTS: u32 = 1 << 14;

/// The most bytes one slot pins: the kernel refuses a fixed buffer above
/// 1 GiB.
pub(crate) const PIECE: usize = 1 << 30;

/// Identifies the operation that failed during [`begin`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinStep {
    /// The read of the host's posture, ahead of the ring.
    Posture,
    /// `io_uring_setup`.
    Ring,
    /// The registration of the ring's empty table.
    Table,
    /// The pin of a piece of the arena's range.
    Arena,
    /// The installation of the linked EAL's page hold.
    Library,
    /// The pin of a page the EAL mapped, behind the EAL's start.
    Page,
}

/// The failed step of [`begin`] and its error number. Its `Debug` and
/// `Display` texts name the cause, so a line that prints a start's error as
/// it reads tells an operator what to change.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct PinError {
    pub step: PinStep,
    pub code: i32,
}

impl PinError {
    fn cause(&self) -> &'static str {
        match (self.step, self.code) {
            (PinStep::Posture, _) => {
                "the kernel's IOMMU class or VFIO's no-IOMMU parameter could not be read, so nothing tells whether a device is given frames; start the process where /sys/class/iommu lists with no mount over it and where /sys/module/vfio/parameters/enable_unsafe_noiommu_mode is absent or reads"
            }
            (_, libc::ENOSPC) => "the ring's table of 16,384 ranges is full",
            (PinStep::Library, libc::ENOSYS) => {
                "the linked native install was built without the EAL's page hold; build it again with crates/spdk-sys/native/install.sh build"
            }
            (PinStep::Library, _) => "the linked EAL refused its page hold",
            (_, libc::EPERM) => {
                "io_uring is switched off for this process, by the sysctl kernel.io_uring_disabled or by a system call filter"
            }
            (_, libc::ENOSYS) => "this kernel has no io_uring",
            (PinStep::Ring | PinStep::Table, libc::ENOMEM) => {
                "the kernel had no memory for the ring, or the ring is above the limit on locked memory (RLIMIT_MEMLOCK, the unit's LimitMEMLOCK)"
            }
            (PinStep::Arena, libc::ENOMEM) => {
                "the arena is above the limit on locked memory (RLIMIT_MEMLOCK, the unit's LimitMEMLOCK), or the kernel had no memory for the pin"
            }
            (PinStep::Page, libc::ENOMEM) => {
                "a page the EAL mapped is above the limit on locked memory (RLIMIT_MEMLOCK, the unit's LimitMEMLOCK), or the kernel had no memory for the pin"
            }
            _ => "the kernel refused the call",
        }
    }
}

impl fmt::Debug for PinError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PinError")
            .field("step", &self.step)
            .field("code", &self.code)
            .field("cause", &self.cause())
            .finish()
    }
}

impl fmt::Display for PinError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { step, code } = *self;
        let number = match code {
            0 => String::new(),
            code => format!(" with error {code}"),
        };
        write!(
            f,
            "on a host with no IOMMU a device is given each page's frame, and the pin that keeps the pages at their frames failed at {step:?}{number}: {}",
            self.cause()
        )
    }
}

/// The kernel's two calls on a ring's table, behind a seam a case scripts.
pub(crate) trait Ring {
    /// Registers `va..va + len` as the fixed buffer of `slot`, which pins
    /// its pages; an error holds the call's error number.
    fn pin(&mut self, slot: u32, va: usize, len: usize) -> Result<(), i32>;
    /// Empties `slot`, which ends the pin of its range.
    fn unpin(&mut self, slot: u32) -> Result<(), i32>;
}

impl Ring for Box<dyn Ring + Send> {
    fn pin(&mut self, slot: u32, va: usize, len: usize) -> Result<(), i32> {
        (**self).pin(slot, va, len)
    }

    fn unpin(&mut self, slot: u32) -> Result<(), i32> {
        (**self).unpin(slot)
    }
}

/// A ring's table and the ranges in it.
pub(crate) struct Pins<R> {
    ring: R,
    /// Each pinned piece by its base address: its slot and its length.
    pieces: BTreeMap<usize, (u32, usize)>,
    /// Slots that [`unpin`](Self::unpin) emptied.
    free: Vec<u32>,
    /// The first slot that no pin has filled.
    next: u32,
    keepers: BTreeSet<u16>,
    kept: Vec<u32>,
}

impl<R: Ring> Pins<R> {
    pub(crate) fn new(ring: R) -> Self {
        Self {
            ring,
            pieces: BTreeMap::new(),
            free: Vec::new(),
            next: 0,
            keepers: BTreeSet::new(),
            kept: Vec::new(),
        }
    }

    /// The base and the end of the piece that holds `at`.
    fn piece(&self, at: usize) -> Option<(usize, usize)> {
        let (&base, &(_, len)) = self.pieces.range(..=at).next_back()?;
        (at - base < len).then_some((base, base + len))
    }

    /// Pins `va..va + len` where the table does not hold the range, and
    /// tells whether this call pinned it: a caller ends only a pin its own
    /// call made.
    ///
    /// # Errors
    ///
    /// As [`pin`](Self::pin).
    pub(crate) fn cover(&mut self, va: usize, len: usize) -> Result<bool, i32> {
        if self.covers(va, len) {
            return Ok(false);
        }
        self.pin(va, len).map(|()| true)
    }

    /// Whether the table's pieces hold every byte of `va..va + len`.
    pub(crate) fn covers(&self, va: usize, len: usize) -> bool {
        let Some(end) = va.checked_add(len) else {
            return false;
        };
        let mut at = va;
        while at < end {
            match self.piece(at) {
                Some((_, piece_end)) => at = piece_end,
                None => return false,
            }
        }
        true
    }

    /// Pins `va..va + len` in pieces of at most [`PIECE`] bytes. A refused
    /// piece unpins the pieces this call pinned.
    ///
    /// # Errors
    ///
    /// `EINVAL` for an empty range and for one that passes the end of the
    /// address space, `EEXIST` for a range that meets a pinned piece,
    /// `ENOSPC` when every slot is full, and the ring's error number.
    pub(crate) fn pin(&mut self, va: usize, len: usize) -> Result<(), i32> {
        let end = va.checked_add(len).filter(|_| len != 0);
        let end = end.ok_or(libc::EINVAL)?;
        if self.piece(va).is_some() || self.pieces.range(va..end).next().is_some() {
            return Err(libc::EEXIST);
        }
        for base in (va..end).step_by(PIECE) {
            let piece = PIECE.min(end - base);
            let pinned = self.slot().and_then(|slot| {
                self.ring
                    .pin(slot, base, piece)
                    .inspect_err(|_| self.free.push(slot))
                    .map(|()| slot)
            });
            match pinned {
                Ok(slot) => self.pieces.insert(base, (slot, piece)),
                Err(code) => {
                    self.unpin(va, base - va);
                    return Err(code);
                }
            };
        }
        Ok(())
    }

    fn slot(&mut self) -> Result<u32, i32> {
        if let Some(slot) = self.free.pop() {
            return Ok(slot);
        }
        if self.next == SLOTS {
            return Err(libc::ENOSPC);
        }
        self.next += 1;
        Ok(self.next - 1)
    }

    /// Unpins each piece that lies in `va..va + len` and drops it from
    /// `pieces`, so [`covers`](Self::covers) stops reporting its addresses,
    /// which another mapping can take. A slot the ring fails to empty stays
    /// out of `free`: its pages stay pinned until the ring ends.
    pub(crate) fn unpin(&mut self, va: usize, len: usize) {
        let end = va.saturating_add(len);
        let inside: Vec<usize> = self
            .pieces
            .range(va..end)
            .filter(|&(&base, &(_, len))| base + len <= end)
            .map(|(&base, _)| base)
            .collect();
        for base in inside {
            let (slot, _) = self.pieces.remove(&base).expect("the piece was listed");
            match self.keepers.is_empty() {
                true => self.empty(slot),
                false => self.kept.push(slot),
            }
        }
    }

    fn empty(&mut self, slot: u32) {
        if self.ring.unpin(slot).is_ok() {
            self.free.push(slot);
        }
    }

    pub(crate) fn keep(&mut self, port: u16) {
        self.keepers.insert(port);
    }

    pub(crate) fn give_back(&mut self, port: u16) {
        self.keepers.remove(&port);
        if self.keepers.is_empty() {
            for slot in std::mem::take(&mut self.kept) {
                self.empty(slot);
            }
        }
    }
}

const IORING_UNREGISTER_BUFFERS: c_uint = 1;
const IORING_REGISTER_BUFFERS2: c_uint = 15;
const IORING_REGISTER_BUFFERS_UPDATE: c_uint = 16;
const IORING_RSRC_REGISTER_SPARSE: u32 = 1;

#[repr(C)]
#[derive(Default)]
struct RsrcRegister {
    nr: u32,
    flags: u32,
    resv2: u64,
    data: u64,
    tags: u64,
}

#[repr(C)]
#[derive(Default)]
struct RsrcUpdate {
    offset: u32,
    resv: u32,
    data: u64,
    tags: u64,
    nr: u32,
    resv2: u32,
}

fn errno() -> i32 {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

/// The host kernel's ring with its empty table of [`SLOTS`] fixed buffers.
/// Its drop unregisters the table, which ends every pin ahead of the close.
pub(crate) struct KernelRing(OwnedFd);

impl KernelRing {
    /// Makes the ring and registers its empty table.
    ///
    /// # Errors
    ///
    /// [`PinStep::Ring`] or [`PinStep::Table`] with the kernel's error
    /// number: `EPERM` where io_uring is switched off for the process,
    /// `ENOSYS` on a kernel without it, `ENOMEM` above the limit on locked
    /// memory.
    pub(crate) fn open() -> Result<Self, PinError> {
        let mut params = [0u64; 15];
        let words = [
            1,
            params.as_mut_ptr().expose_provenance() as Word,
            0,
            0,
            0,
            0,
        ];
        // SAFETY: `io_uring_setup` takes one entry by value and reads and fills the 120 bytes of `io_uring_params` at `params`, which outlives the call. A descriptor it returns is new to the process.
        let ring = unsafe { raw(libc::SYS_io_uring_setup, words) };
        let ring = c_int::try_from(ring).ok().filter(|ring| *ring >= 0);
        let ring = ring.ok_or_else(|| PinError {
            step: PinStep::Ring,
            code: errno(),
        })?;
        // SAFETY: a nonnegative result is a descriptor this call made, which this value alone owns.
        let ring = Self(unsafe { OwnedFd::from_raw_fd(ring) });
        let table = RsrcRegister {
            nr: SLOTS,
            flags: IORING_RSRC_REGISTER_SPARSE,
            ..RsrcRegister::default()
        };
        ring.register(IORING_REGISTER_BUFFERS2, &table)
            .map_err(|code| PinError {
                step: PinStep::Table,
                code,
            })?;
        Ok(ring)
    }

    fn register<T>(&self, opcode: c_uint, argument: &T) -> Result<(), i32> {
        let words = [
            Word::from(self.0.as_raw_fd()),
            Word::from(opcode),
            std::ptr::from_ref(argument).expose_provenance() as Word,
            size_of::<T>() as Word,
            0,
            0,
        ];
        // SAFETY: `io_uring_register` reads the structure `opcode` names at `argument`, of the size given, which outlives the call, and the one range that structure names. It takes page references of that range and writes no byte of it, and it leaves this process's descriptors and mappings as they are.
        let result = unsafe { raw(libc::SYS_io_uring_register, words) };
        if result < 0 { Err(errno()) } else { Ok(()) }
    }

    fn update(&mut self, slot: u32, va: usize, len: usize) -> Result<(), i32> {
        let range = libc::iovec {
            iov_base: va as *mut c_void,
            iov_len: len,
        };
        let update = RsrcUpdate {
            offset: slot,
            data: std::ptr::from_ref(&range).expose_provenance() as u64,
            nr: 1,
            ..RsrcUpdate::default()
        };
        self.register(IORING_REGISTER_BUFFERS_UPDATE, &update)
    }
}

impl Ring for KernelRing {
    fn pin(&mut self, slot: u32, va: usize, len: usize) -> Result<(), i32> {
        self.update(slot, va, len)
    }

    fn unpin(&mut self, slot: u32) -> Result<(), i32> {
        self.update(slot, 0, 0)
    }
}

impl Drop for KernelRing {
    fn drop(&mut self) {
        let ring = Word::from(self.0.as_raw_fd());
        let words = [ring, Word::from(IORING_UNREGISTER_BUFFERS), 0, 0, 0, 0];
        // SAFETY: the call takes a null argument and a count of 0, so it reads no memory; it drops the ring's page references and touches no mapping.
        unsafe { raw(libc::SYS_io_uring_register, words) };
    }
}

/// The library's setter of its page hold: it takes the two functions, or two
/// `None`s that take them away, and answers 0 once it holds what it was given.
type Library = Box<dyn Fn(Option<Hold>, Option<Release>) -> c_int + Send>;

/// The process's ring, the setter that gave the library its hold, and the
/// first hold the table refused.
struct Process {
    pins: Pins<Box<dyn Ring + Send>>,
    library: Library,
    refused: Option<PinError>,
}

/// The process's one ring and table, from [`install`] or [`begin`] until
/// [`end`]. The library holds [`hold`] and [`released`] exactly while this
/// is `Some`.
static PINS: Mutex<Option<Process>> = Mutex::new(None);

fn pins() -> MutexGuard<'static, Option<Process>> {
    PINS.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) type Hold = unsafe extern "C" fn(addr: *mut c_void, len: usize) -> c_int;
pub(crate) type Release = unsafe extern "C" fn(addr: *mut c_void, len: usize);

/// The EAL's page hold: pins `addr..addr + len` in the process's table.
/// Returns 0, and -1 where the table refuses the range, on which the EAL
/// fails the page's allocation. The first refusal is kept with its error
/// number for [`refused`].
unsafe extern "C" fn hold(addr: *mut c_void, len: usize) -> c_int {
    let mut process = pins();
    let Some(process) = process.as_mut() else {
        return -1;
    };
    match process.pins.pin(addr.addr(), len) {
        Ok(()) => 0,
        Err(code) => {
            let step = PinStep::Page;
            process.refused.get_or_insert(PinError { step, code });
            -1
        }
    }
}

/// The end of the EAL's page hold, which the EAL calls behind a page's unmap.
unsafe extern "C" fn released(addr: *mut c_void, len: usize) {
    release(addr.addr(), len);
}

fn kernel_ring() -> Result<Box<dyn Ring + Send>, PinError> {
    KernelRing::open().map(|ring| Box::new(ring) as Box<dyn Ring + Send>)
}

fn linked_eal(hold: Option<Hold>, release: Option<Release>) -> c_int {
    // SAFETY: the callers run ahead of the environment's initialization or behind its end, so no thread of the EAL runs, and both functions are items of this module.
    unsafe { sys::spdk_sys_page_hold_set(hold, release) }
}

/// The environment's step ahead of its initialization, on a posture in
/// which a registration gives a device frames ([`DmaObserved::frames`]): it
/// makes the ring and installs the EAL's page hold, where no ring stands,
/// so the EAL pins each page it maps under every caller of the
/// environment. `Ok(true)` tells that this call made the ring, and that
/// caller ends it ([`end`]) behind its devices' proven stop. `Ok(false)`
/// tells that a ring stood, which the caller that made it ends.
///
/// # Errors
///
/// The failed step with its error number, with no ring left.
pub(crate) fn install() -> Result<bool, PinError> {
    install_with(kernel_ring, linked_eal)
}

/// Whether a registration on this host gives a device frames, by the
/// kernel's own files: `None` where a reading that would decide is missing.
pub(crate) fn posture() -> Option<bool> {
    DmaObserved::read(&NativeDma).frames()
}

/// Makes the ring through `ring` and gives the library its two functions
/// through `library`, and answers `true`. A ring that stands is kept as it
/// is, with the answer `false`: the library holds the functions since that
/// ring was made.
pub(crate) fn install_with(
    ring: impl FnOnce() -> Result<Box<dyn Ring + Send>, PinError>,
    library: impl Fn(Option<Hold>, Option<Release>) -> c_int + Send + 'static,
) -> Result<bool, PinError> {
    let mut process = pins();
    if process.is_some() {
        return Ok(false);
    }
    let made = Pins::new(ring()?);
    match library(Some(hold), Some(released)) {
        0 => {
            *process = Some(Process {
                pins: made,
                library: Box::new(library),
                refused: None,
            });
            Ok(true)
        }
        code => Err(PinError {
            step: PinStep::Library,
            code: code.saturating_abs(),
        }),
    }
}

/// Begins the process's pin over the host's kernel and the linked EAL, for a
/// start on a posture that gives a device frames, ahead of its environment:
/// makes the ring, installs the EAL's page hold and pins the arena's range
/// `base..base + extent`. The answer is [`install`]'s: whether this call
/// made the ring, which its caller then ends.
///
/// # Errors
///
/// The failed step with its error number. Nothing stays pinned behind a
/// failure, and a ring this call made is ended.
pub(crate) fn begin(base: usize, extent: usize) -> Result<bool, PinError> {
    begin_with(kernel_ring, linked_eal, base, extent)
}

/// [`begin`] over the ring `ring` makes and the setter `library`.
pub(crate) fn begin_with(
    ring: impl FnOnce() -> Result<Box<dyn Ring + Send>, PinError>,
    library: impl Fn(Option<Hold>, Option<Release>) -> c_int + Send + 'static,
    base: usize,
    extent: usize,
) -> Result<bool, PinError> {
    let made = install_with(ring, library)?;
    let pinned = arena(base, extent).map_err(|code| PinError {
        step: PinStep::Arena,
        code,
    });
    if pinned.is_err() && made {
        end();
    }
    pinned.map(|_| made)
}

/// Pins `va..va + len` in the process's table, where the table does not
/// hold the range already, and tells whether this call pinned it: the
/// arena's range, ahead of the read of its frames.
///
/// # Errors
///
/// `ENXIO` where no ring stands, and the table's error number.
pub(crate) fn arena(va: usize, len: usize) -> Result<bool, i32> {
    match pins().as_mut() {
        None => Err(libc::ENXIO),
        Some(process) => process.pins.cover(va, len),
    }
}

/// The first hold of a page that the table refused since the ring was made,
/// which the environment reads once its initialization returned.
pub(crate) fn refused() -> Option<PinError> {
    pins().as_ref().and_then(|process| process.refused)
}

/// Whether the process's table holds every byte of `va..va + len`.
#[cfg(test)]
pub(crate) fn covers(va: usize, len: usize) -> bool {
    let process = pins();
    process
        .as_ref()
        .is_some_and(|process| process.pins.covers(va, len))
}

/// Takes the pieces that lie in `va..va + len` out of the process's table.
pub(crate) fn release(va: usize, len: usize) {
    if let Some(process) = pins().as_mut() {
        process.pins.unpin(va, len);
    }
}

/// When the library unmaps a page after [`keep`], the kernel retains its frame until [`give_back`].
pub(crate) fn keep(port: u16) {
    if let Some(process) = pins().as_mut() {
        process.pins.keep(port);
    }
}

pub(crate) fn give_back(port: u16) {
    if let Some(process) = pins().as_mut() {
        process.pins.give_back(port);
    }
}

/// Ends the process's pin. The library's page hold is taken away first, so
/// a later environment of the process meets none, and the ring's drop then
/// unregisters the table and closes the ring. The caller has seen the
/// devices' memory access end, and no thread of the EAL runs.
pub(crate) fn end() {
    if let Some(process) = pins().take() {
        (process.library)(None, None);
    }
}
