use std::collections::BTreeMap;
use std::ffi::{c_int, c_uint, c_void};
use std::fmt;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::sync::{Mutex, MutexGuard, PoisonError};

use spdk_sys as sys;

use super::dma::{DmaObserved, NativeDma};
use super::named::{Check, Outside, Unlaid};
use crate::bind::{HeldMemory, Word, raw};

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
    /// A held start's reading of the posture at its environment's initialization gives a device no
    /// frames: the start is refused ahead of the latch and of the library's call, since no check
    /// would stand over the pages the library maps.
    Reread,
    /// A held start's table of mappings did not open, so nothing tells where a range lies.
    Mappings,
    /// A held start's list was not laid in its directory.
    List,
    /// A held start refused a range: it does not lie in a named file of the start's directory, the
    /// table of mappings did not read as far as the range, or the start's list did not take it.
    Outside(Outside),
}

impl PinStep {
    /// Whether the step refused a page the native library mapped, inside or behind the call of the
    /// library's initialization.
    pub(crate) fn of_the_library(self) -> bool {
        matches!(
            self,
            Self::Page | Self::Outside(Outside { library: true, .. })
        )
    }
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
            (PinStep::Reread, _) => {
                "the start keeps its device memory in named files, as a start does on a host whose posture gives a device frames, and the posture read at its environment's initialization gives none: the kernel lists an IOMMU unit there, or VFIO is not in its no-IOMMU mode, or neither could be read for a start that is allowed no device; with no frames by that reading nothing checks the pages the native library maps, so the start is refused ahead of the library's call and nothing was probed; start the process again once /sys/class/iommu and /sys/module/vfio/parameters/enable_unsafe_noiommu_mode read as they will stay"
            }
            (PinStep::Mappings, _) => {
                "the process's table of mappings, /proc/self/maps, did not open, so nothing tells in which file a page lies"
            }
            (PinStep::List, libc::ENOMEM | libc::EFAULT) => {
                "the start's list, the file held-pages of its directory, found no page: the pool is short of one, or a limit on this start, as the hugetlb limit of its control group, refused it"
            }
            (PinStep::List, libc::EEXIST) => {
                "the start's list could not be laid: a file held-pages stands in its directory already"
            }
            (PinStep::List, _) => {
                "the start's list, the file held-pages of its directory, could not be laid"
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
        // A refused range's cause is its own words, with its addresses and what the kernel reads there: a start's line prints this form.
        let outside = match self.step {
            PinStep::Outside(outside) => Some(outside.to_string()),
            _ => None,
        };
        let cause = outside.as_deref().unwrap_or_else(|| self.cause());
        f.debug_struct("PinError")
            .field("step", &self.step)
            .field("code", &self.code)
            .field("cause", &cause)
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
        match step {
            PinStep::Outside(outside) => write!(f, "{outside}"),
            PinStep::Reread | PinStep::Mappings | PinStep::List => write!(
                f,
                "on a host with no IOMMU a start lets a range into a device's reach only from a named file of its directory, and its check of that failed at {step:?}{number}: {}",
                self.cause()
            ),
            _ => write!(
                f,
                "on a host with no IOMMU a device is given each page's frame, and the pin that keeps the pages at their frames failed at {step:?}{number}: {}",
                self.cause()
            ),
        }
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
    pieces: BTreeMap<usize, (u32, usize)>,
    free: Vec<u32>,
    next: u32,
}

impl<R: Ring> Pins<R> {
    pub(crate) fn new(ring: R) -> Self {
        Self {
            ring,
            pieces: BTreeMap::new(),
            free: Vec::new(),
            next: 0,
        }
    }

    fn piece(&self, at: usize) -> Option<(usize, usize)> {
        let (&base, &(_, len)) = self.pieces.range(..=at).next_back()?;
        (at - base < len).then_some((base, base + len))
    }

    /// The pinned ranges, each run of adjoining pieces as one range.
    fn ranges(&self) -> Vec<(usize, usize)> {
        let mut ranges: Vec<(usize, usize)> = Vec::new();
        for (&base, &(_, len)) in &self.pieces {
            match ranges.last_mut() {
                Some((start, held)) if *start + *held == base => *held += len,
                _ => ranges.push((base, len)),
            }
        }
        ranges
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
                    .inspect_err(|_| self.spare(slot))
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
        // The room for the slot's way back is taken here, with the slot, for it and for the slot of each piece that stands pinned. A host that gives none leaves the slot without room, and its unpin then leaves it unused.
        let _ = self.free.try_reserve(self.pieces.len() + 1);
        self.next += 1;
        Ok(self.next - 1)
    }

    /// Puts `slot` back for a later pin where `free` has the room for it, which [`slot`](Self::slot) took where it first gave the slot out, and leaves it unused where that room was refused. `free` never grows here, so an unpin asks the host for no memory: a hosted start unpins its arena between its failed initialization and its hold, where a refused allocation would end the process.
    fn spare(&mut self, slot: u32) {
        if self.free.len() < self.free.capacity() {
            self.free.push(slot);
        }
    }

    /// Takes out the pieces that lie whole inside `va..va + len`, in the order of their addresses, by a walk from each piece to the next one inside the range, with no list of them. A piece that reaches past the range's end stays pinned, and so does one that begins ahead of `va`.
    pub(crate) fn unpin(&mut self, va: usize, len: usize) {
        let end = va.saturating_add(len);
        let mut at = va;
        while let Some((&base, &(slot, piece))) = self.pieces.range(at..end).next() {
            // The pieces overlap nowhere, so one that reaches past the end is the last that begins inside the range.
            if base + piece > end {
                break;
            }
            at = base + piece;
            self.pieces.remove(&base);
            if self.ring.unpin(slot).is_ok() {
                self.spare(slot);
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
    /// A held start's check of its ranges and its list, from the installation that named its directory.
    check: Option<Check>,
}

impl Process {
    /// Lets `va..va + len` in: pins it, on a held start behind the check that it lies in a named file
    /// of the start's directory, and writes its lines into the start's list ahead of the answer. A
    /// range whose lines the list does not take leaves the table again.
    fn admit(&mut self, va: usize, len: usize, library: bool) -> Result<(), PinError> {
        let outside = |reading| {
            let refused = Outside {
                va,
                len,
                library,
                reading,
            };
            PinError {
                step: PinStep::Outside(refused),
                code: 0,
            }
        };
        let lines = match self.check.as_mut() {
            Some(check) => Some(check.placed(va, len).map_err(outside)?),
            None => None,
        };
        let step = if library {
            PinStep::Page
        } else {
            PinStep::Arena
        };
        self.pins
            .pin(va, len)
            .map_err(|code| PinError { step, code })?;
        let listed = self.check.as_mut().zip(lines);
        if let Some(Err(reading)) = listed.map(|(check, lines)| check.list(&lines)) {
            self.pins.unpin(va, len);
            return Err(outside(reading));
        }
        Ok(())
    }

    /// Installs a held start's check over `directory`, once: it lays the list first, and then
    /// walks each range that was pinned ahead of this call, as the arena of a start that pins it
    /// ahead of its environment, through the check and into the list.
    fn name(&mut self, directory: &HeldMemory) -> Result<(), PinError> {
        if self.check.is_some() {
            return Ok(());
        }
        let mut check = Check::over(directory).map_err(|unlaid| match unlaid {
            Unlaid::Mappings(code) => PinError {
                step: PinStep::Mappings,
                code,
            },
            Unlaid::List(code) => PinError {
                step: PinStep::List,
                code,
            },
        })?;
        for (va, len) in self.pins.ranges() {
            let listed = check.placed(va, len);
            let listed = listed.and_then(|lines| check.list(&lines));
            listed.map_err(|reading| {
                let refused = Outside {
                    va,
                    len,
                    library: false,
                    reading,
                };
                PinError {
                    step: PinStep::Outside(refused),
                    code: 0,
                }
            })?;
        }
        self.check = Some(check);
        Ok(())
    }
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
    match process.admit(addr.addr(), len, true) {
        Ok(()) => 0,
        Err(refused) => {
            process.refused.get_or_insert(refused);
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

pub(crate) fn install(named: Option<&HeldMemory>) -> Result<bool, PinError> {
    install_with(kernel_ring, linked_eal, named)
}

pub(crate) fn posture() -> Option<bool> {
    DmaObserved::read(&NativeDma).frames()
}

/// Makes the process's ring and gives the library its page hold, where none stands, and tells
/// whether this call made them. With `named`, a held start's directory, it then installs the
/// start's check over that directory. Behind a call that returns `Ok`, every range that stood
/// pinned lies in a named file of the directory and stands in the start's list, and each later pin
/// refuses a range that does not, by [`PinStep::Outside`]. The call refuses by
/// [`PinStep::Mappings`], [`PinStep::List`] or [`PinStep::Outside`], and a refused call installs no
/// check. A call that made the ring and then refuses ends the ring again.
pub(crate) fn install_with(
    ring: impl FnOnce() -> Result<Box<dyn Ring + Send>, PinError>,
    library: impl Fn(Option<Hold>, Option<Release>) -> c_int + Send + 'static,
    named: Option<&HeldMemory>,
) -> Result<bool, PinError> {
    let mut process = pins();
    let made = process.is_none();
    if made {
        let pins = Pins::new(ring()?);
        let code = library(Some(hold), Some(released));
        if code != 0 {
            return Err(PinError {
                step: PinStep::Library,
                code: code.saturating_abs(),
            });
        }
        *process = Some(Process {
            pins,
            library: Box::new(library),
            refused: None,
            check: None,
        });
    }
    let named = named.zip(process.as_mut());
    let checked = named.map_or(Ok(()), |(directory, standing)| standing.name(directory));
    if checked.is_err()
        && made
        && let Some(ended) = process.take()
    {
        (ended.library)(None, None);
    }
    checked.map(|()| made)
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
    let made = install_with(ring, library, None)?;
    let pinned = arena(base, extent);
    if pinned.is_err() && made {
        end();
    }
    pinned.map(|_| made)
}

/// Pins `va..va + len` for the start, where the table does not hold the range already, and tells
/// whether this call pinned it. On a held start the range passes the start's check and enters its
/// list first.
pub(crate) fn arena(va: usize, len: usize) -> Result<bool, PinError> {
    match pins().as_mut() {
        None => Err(PinError {
            step: PinStep::Arena,
            code: libc::ENXIO,
        }),
        Some(process) if process.pins.covers(va, len) => Ok(false),
        Some(process) => process.admit(va, len, false).map(|()| true),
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
