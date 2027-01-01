use std::ffi::{c_int, c_uint, c_void};
use std::fmt;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::sync::{Mutex, MutexGuard, PoisonError};

use spdk_sys as sys;

use super::dma::{DmaObserved, NativeDma};
use crate::bind::{Word, raw};

pub(crate) const SLOTS: u32 = 1 << 14;

pub(crate) const PIECE: usize = 1 << 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinStep {
    Posture,
    Ring,
    Table,
    Arena,
    Library,
    Page,
}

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

pub(crate) trait Ring {
    fn pin(&mut self, slot: u32, va: usize, len: usize) -> Result<(), i32>;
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

pub(crate) struct Pins<R> {
    ring: R,
    /// The pinned pieces, each its base, its slot and its length, in the order of their bases. NOTHING OF THE TABLE GROWS BEHIND ITS MAKING: the list has room for every slot of the table from the table's making on, which stands ahead of the native initialization. The EAL calls the page hold for each page it maps, and it maps pages behind that initialization's bus probe as well, where the timers' initialization asks the heap for its memory: a hold that asked the allocator there, for a node of a map, would end the process at a refused allocation with a device in reach of memory. A piece holds one slot, so the list never holds more pieces than slots.
    pieces: Vec<(usize, u32, usize)>,
    /// The slots that pieces left, with room for every slot of the table from the table's making on, which stands ahead of the native initialization: an unpin runs where a start releases behind its bus probe, with a device in reach of memory, where an allocation that fails ends the process ahead of the start's asking of its function.
    free: Vec<u32>,
    next: u32,
}

impl<R: Ring> Pins<R> {
    pub(crate) fn new(ring: R) -> Self {
        Self {
            ring,
            pieces: Vec::with_capacity(SLOTS as usize),
            free: Vec::with_capacity(SLOTS as usize),
            next: 0,
        }
    }

    /// The place in the list of the first piece whose base is `at` or behind it.
    fn from(&self, at: usize) -> usize {
        self.pieces.partition_point(|&(base, ..)| base < at)
    }

    fn piece(&self, at: usize) -> Option<(usize, usize)> {
        let behind = self.pieces.partition_point(|&(base, ..)| base <= at);
        let &(base, _, len) = self.pieces.get(behind.checked_sub(1)?)?;
        (at - base < len).then_some((base, base + len))
    }

    pub(crate) fn cover(&mut self, va: usize, len: usize) -> Result<bool, i32> {
        if self.covers(va, len) {
            return Ok(false);
        }
        self.pin(va, len).map(|()| true)
    }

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

    /// Pins the range in pieces of at most [`PIECE`] bytes and asks the allocator for nothing, as the room of `pieces` states why.
    pub(crate) fn pin(&mut self, va: usize, len: usize) -> Result<(), i32> {
        let end = va.checked_add(len).filter(|_| len != 0);
        let end = end.ok_or(libc::EINVAL)?;
        let inside = |&(base, ..): &(usize, u32, usize)| base < end;
        if self.piece(va).is_some() || self.pieces.get(self.from(va)).is_some_and(inside) {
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
                Ok(slot) => {
                    let at = self.from(base);
                    self.pieces.insert(at, (base, slot, piece));
                }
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

    /// Takes out of the table each piece that lies whole in the range. It asks the allocator for nothing, as the room of `free` states why: the pieces leave the list in one move, and no second list of them is made. The pieces are in the order of their bases and do not overlap, so of the pieces whose base lies in the range only the last can reach past its end, and that one stays.
    pub(crate) fn unpin(&mut self, va: usize, len: usize) {
        let end = va.saturating_add(len);
        let (first, behind) = (self.from(va), self.from(end));
        let whole = |&(base, _, piece): &(usize, u32, usize)| base + piece <= end;
        let last = behind.checked_sub(1).filter(|last| *last >= first);
        let stays = last.is_some_and(|last| !whole(&self.pieces[last]));
        let out = first..behind - usize::from(stays);
        for (_, slot, _) in self.pieces.drain(out) {
            if self.ring.unpin(slot).is_ok() {
                self.free.push(slot);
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

pub(crate) struct KernelRing(OwnedFd);

impl KernelRing {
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
        let ring = unsafe { raw(libc::SYS_io_uring_setup, words) };
        let ring = c_int::try_from(ring).ok().filter(|ring| *ring >= 0);
        let ring = ring.ok_or_else(|| PinError {
            step: PinStep::Ring,
            code: errno(),
        })?;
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
        unsafe { raw(libc::SYS_io_uring_register, words) };
    }
}

type Library = Box<dyn Fn(Option<Hold>, Option<Release>) -> c_int + Send>;

struct Process {
    pins: Pins<Box<dyn Ring + Send>>,
    library: Library,
    refused: Option<PinError>,
}

static PINS: Mutex<Option<Process>> = Mutex::new(None);

fn pins() -> MutexGuard<'static, Option<Process>> {
    PINS.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) type Hold = unsafe extern "C" fn(addr: *mut c_void, len: usize) -> c_int;
pub(crate) type Release = unsafe extern "C" fn(addr: *mut c_void, len: usize);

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

unsafe extern "C" fn released(addr: *mut c_void, len: usize) {
    release(addr.addr(), len);
}

fn kernel_ring() -> Result<Box<dyn Ring + Send>, PinError> {
    KernelRing::open().map(|ring| Box::new(ring) as Box<dyn Ring + Send>)
}

fn linked_eal(hold: Option<Hold>, release: Option<Release>) -> c_int {
    unsafe { sys::spdk_sys_page_hold_set(hold, release) }
}

pub(crate) fn install() -> Result<bool, PinError> {
    install_with(kernel_ring, linked_eal)
}

pub(crate) fn posture() -> Option<bool> {
    DmaObserved::read(&NativeDma).frames()
}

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

pub(crate) fn begin(base: usize, extent: usize) -> Result<bool, PinError> {
    begin_with(kernel_ring, linked_eal, base, extent)
}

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

pub(crate) fn arena(va: usize, len: usize) -> Result<bool, i32> {
    match pins().as_mut() {
        None => Err(libc::ENXIO),
        Some(process) => process.pins.cover(va, len),
    }
}

pub(crate) fn refused() -> Option<PinError> {
    pins().as_ref().and_then(|process| process.refused)
}

#[cfg(test)]
pub(crate) fn covers(va: usize, len: usize) -> bool {
    let process = pins();
    process
        .as_ref()
        .is_some_and(|process| process.pins.covers(va, len))
}

pub(crate) fn release(va: usize, len: usize) {
    if let Some(process) = pins().as_mut() {
        process.pins.unpin(va, len);
    }
}

pub(crate) fn end() {
    if let Some(process) = pins().take() {
        (process.library)(None, None);
    }
}
