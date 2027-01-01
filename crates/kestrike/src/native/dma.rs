//! The DMA posture of the process and the native calls the arena
//! registration makes, behind the [`DmaPort`] seam.
//!
//! [`DmaMode::select`] admits two postures: VA IOVAs with a guest IOMMU and
//! VFIO in IOMMU mode, or PA IOVAs on an allowlisted host with no guest IOMMU
//! and VFIO in no-IOMMU mode. Every other combination is contradictory or
//! unsupported and refused, so the mode is observed, never inferred. A start
//! reads the rule's two host observations ahead of its environment as well
//! ([`DmaObserved`]), through the port's own readers.

use std::ffi::c_void;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use spdk_sys as sys;

use crate::bind::{Host, STATUS_BYTES};
use crate::storage::{LinuxPlatform, Platform};

/// DPDK's effective IOVA mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IovaMode {
    Va,
    Pa,
    /// DPDK has not chosen, which no running environment reports.
    Undecided,
}

/// The device-facing posture the registration runs in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DmaMode {
    /// IOVA is the virtual address; one checked VFIO container mapping covers the arena.
    Iommu,
    /// IOVA is each hugepage's physical address; no IOMMU mapping exists and
    /// the devices get no DMA isolation.
    NoIommu,
}

/// Which postures this host may run in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DmaPolicy {
    /// Whether this host is on the no-IOMMU allowlist.
    pub allow_no_iommu: bool,
}

/// One of the two roads on which the kernel moves a huge page by itself, as
/// a start found it where the host does not show it closed. The rule that
/// asks for both closed is FRAME-HELD: a start with no IOMMU gives a device
/// a huge page's physical address only where the kernel has no contiguous
/// memory and offlines no page softly, and a reading that fails shows
/// neither.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenRoad {
    /// The kernel's contiguous memory areas (CMA) hold this many bytes
    /// together. An allocation from an area moves whatever stands in the
    /// range it takes.
    ContiguousMemory { bytes: u64 },
    /// `vm.enable_soft_offline` is 1: the kernel moves the content of a page
    /// with many corrected memory errors.
    SoftOffline,
    /// The kernel does the same and has no switch for it.
    UnswitchedSoftOffline,
    /// The areas' size did not read, with the kind of that failure.
    ContiguousMemoryUnread(io::ErrorKind),
    /// The switch did not read, with the kind of that failure.
    SoftOfflineUnread(io::ErrorKind),
}

impl fmt::Display for OpenRoad {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let area =
            "take numa_cma= off the kernel's command line, add cma=0 there and boot the host";
        let switch = "set vm.enable_soft_offline=0";
        let unread = "lift that cause and start where the kernel's own";
        let why = |error| match error {
            io::ErrorKind::Other => {
                "a mount covers its file, or that file or the mount table cannot be read, or the \
                 table fails its check"
                    .to_owned()
            }
            io::ErrorKind::InvalidData => "its text is malformed or past its bound".to_owned(),
            kind => format!("its read failed: {kind}"),
        };
        match *self {
            Self::ContiguousMemory { bytes } => write!(f, "CmaTotal: {} kB: {area}", bytes / 1024),
            Self::SoftOffline => write!(f, "vm.enable_soft_offline = 1: {switch}"),
            Self::UnswitchedSoftOffline => write!(
                f,
                "a kernel that offlines pages softly and has no vm.enable_soft_offline: boot a kernel that has it and {switch}"
            ),
            Self::ContiguousMemoryUnread(error) => write!(
                f,
                "CmaTotal of /proc/meminfo gives no reading, since {}, and a start needs it at 0: {unread} /proc/meminfo reads",
                why(error)
            ),
            Self::SoftOfflineUnread(error) => write!(
                f,
                "vm.enable_soft_offline gives no reading, since {}, and a start needs it at 0: {unread} /proc/sys/vm reads",
                why(error)
            ),
        }
    }
}

/// The one or two roads that FRAME-HELD refuses a host for: a host that
/// shows no IOMMU, no guest IOMMU unit with VFIO in its no-IOMMU mode, whose
/// kernel has contiguous memory, offlines pages softly, or gives no reading
/// of one of the two. Its `Debug` form is its words, so a caller that prints
/// a refused start by `{:?}` prints what stood on the host and the act that
/// closes it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct OpenRoads(pub OpenRoad, pub Option<OpenRoad>);

impl fmt::Display for OpenRoads {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self(first, second) = self;
        write!(
            f,
            "no IOMMU pins a huge page here, and the kernel may move one that a device addresses: {first}"
        )?;
        second.map_or(Ok(()), |road| write!(f, "; and {road}"))
    }
}

impl fmt::Debug for OpenRoads {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

/// FRAME-HELD: a start with no IOMMU gives a device a huge page's physical
/// address only where the host shows that its kernel moves no huge page by
/// itself. The registration reads that address once and nothing pins the
/// page, so behind a move the device reads and writes memory of another
/// owner. The rule asks for both of these and names each that does not hold:
///
/// - the kernel has no contiguous memory;
/// - it offlines no page softly.
///
/// A reading that fails shows neither. Under every other posture the rule
/// reads nothing and holds: with an IOMMU the container's mapping pins each
/// page, and a posture that is neither is refused for its mode.
///
/// Outside the rule stand root's own acts: memory taken offline, a change of
/// a control group's memory nodes, `move_pages`, and a road opened behind
/// this read.
pub(crate) fn frames_held(
    port: &(impl PosturePort + ?Sized),
    guest_iommu: Option<bool>,
    vfio_no_iommu: Option<bool>,
) -> Result<(), OpenRoads> {
    if (guest_iommu, vfio_no_iommu) != (Some(false), Some(true)) {
        return Ok(());
    }
    let contiguous = match port.contiguous_memory() {
        Ok(0) => None,
        Ok(bytes) => Some(OpenRoad::ContiguousMemory { bytes }),
        Err(error) => Some(OpenRoad::ContiguousMemoryUnread(error.kind())),
    };
    let soft_offline = match port.soft_offline() {
        Ok(Some(false)) => None,
        Ok(Some(true)) => Some(OpenRoad::SoftOffline),
        Ok(None) => Some(OpenRoad::UnswitchedSoftOffline),
        Err(error) => Some(OpenRoad::SoftOfflineUnread(error.kind())),
    };
    match (contiguous, soft_offline) {
        (None, None) => Ok(()),
        (Some(road), other) | (other @ None, Some(road)) => Err(OpenRoads(road, other)),
    }
}

/// What a start reads of the host's posture ahead of its environment: the
/// two observations [`DmaMode::select`] takes beside the address mode, which
/// only an initialized environment reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DmaObserved {
    /// Whether the kernel's IOMMU class lists a guest IOMMU unit:
    /// `Some(false)` for an empty class and for an absent one, which is a
    /// reading and no unreadable one; `None` when the class cannot be read
    /// or a mount covers it.
    pub guest_iommu: Option<bool>,
    /// VFIO's no-IOMMU mode, the module's and so the host's, as the first
    /// byte of the module's parameter reads, by the readings of the pinned
    /// DPDK's own reader: `Some(true)` for `Y`, and
    /// `Some(false)` for another byte and where the kernel has no such
    /// parameter, which is a reading too; `None` when the parameter does not
    /// open, other than as absent, or gives no byte, and when a mount covers
    /// the parameter or the calling thread's mount table cannot be read or
    /// fails its check.
    pub vfio_no_iommu: Option<bool>,
    /// The roads that FRAME-HELD refuses this host for under the two
    /// observations above; `None` where the rule holds, and in the reading
    /// that a refusal for the start's policy carries, since closing a road
    /// would not admit a host that the policy forbids.
    pub movable: Option<OpenRoads>,
}

impl DmaObserved {
    /// The two observations as `port` reads them, through the readers the
    /// registration's mode step calls.
    pub(crate) fn read(port: &impl PosturePort) -> Self {
        let (guest_iommu, vfio_no_iommu) = (port.guest_iommu(), port.vfio_no_iommu());
        Self {
            guest_iommu,
            vfio_no_iommu,
            movable: frames_held(port, guest_iommu, vfio_no_iommu).err(),
        }
    }

    pub fn of_host() -> Self {
        Self::read(&NativeDma)
    }

    /// `contained` returns `true` for a guest IOMMU unit with VFIO in its IOMMU mode, and `false` where either
    /// observation is unreadable.
    pub(crate) fn contained(self) -> bool {
        (self.guest_iommu, self.vfio_no_iommu) == (Some(true), Some(false))
    }

    pub fn listed(self, policy: DmaPolicy) -> bool {
        policy.allow_no_iommu && !self.contained()
    }

    /// Whether a registration on this posture can give a device a page's
    /// frame as its address, by the rule's one no-IOMMU row: `Some(true)`
    /// for no guest IOMMU unit with VFIO in its no-IOMMU mode, on which the
    /// environment and a start pin device memory. `Some(false)` where one
    /// reading alone rules that row out, a guest IOMMU unit or VFIO in
    /// another mode. `None` where a reading that would decide is missing.
    pub(crate) fn frames(self) -> Option<bool> {
        match (self.guest_iommu, self.vfio_no_iommu) {
            (Some(true), _) | (_, Some(false)) => Some(false),
            (Some(false), Some(true)) => Some(true),
            (None, _) | (Some(false), None) => None,
        }
    }

    /// Whether [`DmaMode::select`] admits a decided address mode, VA or PA,
    /// for these observations under `policy`. An unreadable IOMMU class
    /// admits nothing, as at the registration's mode step, and neither does a
    /// host that [`frames_held`] refuses. Where this is
    /// `false` the registration refuses whichever mode the environment
    /// chooses. Where it is `true` the registration can still refuse: the
    /// rule admits one mode for the observations, and the environment
    /// chooses the effective one.
    pub(crate) fn admitted(self, policy: DmaPolicy) -> bool {
        if self.movable.is_some() {
            return false;
        }
        self.guest_iommu.is_some_and(|guest_iommu| {
            [IovaMode::Va, IovaMode::Pa].into_iter().any(|iova| {
                DmaMode::select(iova, guest_iommu, self.vfio_no_iommu, policy).is_some()
            })
        })
    }
}

/// The startup report of a registration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DmaReport {
    pub iova_mode: IovaMode,
    pub guest_iommu: bool,
    /// VFIO's no-IOMMU mode as observed; `None` when it could not be read.
    pub vfio_no_iommu: Option<bool>,
    pub mode: DmaMode,
    /// Registered bytes, a whole number of backing pages.
    pub extent: usize,
    pub page_size: usize,
    /// VFIO container mappings in place: one in IOMMU mode once mapped, else zero.
    pub mappings: u32,
    /// Backing pages whose SPDK and DPDK translations verified.
    pub verified_pages: usize,
    /// Backing pages whose page-map entry gave a present, nonzero physical
    /// address, which serves as the page's IOVA: every page in no-IOMMU
    /// mode, none in IOMMU mode, which derives each IOVA from the page's
    /// virtual address. In no-IOMMU mode registration requires a present,
    /// nonzero physical address for each page. `physical_pages` equals
    /// `extent / page_size` in no-IOMMU mode and zero in IOMMU mode.
    pub physical_pages: usize,
    /// The contiguous lengths SPDK returned at the last passing verify,
    /// summed, which together cover every page; zero after a failed one.
    /// `translated_bytes` equals `extent` after a passing verify.
    pub translated_bytes: usize,
}

impl DmaMode {
    /// The posture the observed environment supports under `policy`, if any.
    pub fn select(
        iova: IovaMode,
        guest_iommu: bool,
        vfio_no_iommu: Option<bool>,
        policy: DmaPolicy,
    ) -> Option<Self> {
        match (iova, guest_iommu, vfio_no_iommu) {
            (IovaMode::Va, true, Some(false)) => Some(Self::Iommu),
            (IovaMode::Pa, false, Some(true)) if policy.allow_no_iommu => Some(Self::NoIommu),
            _ => None,
        }
    }
}

pub(crate) trait PosturePort {
    /// Whether the kernel's IOMMU class lists a guest IOMMU unit; `None`
    /// when the class cannot be read or a mount covers it.
    fn guest_iommu(&self) -> Option<bool>;
    /// Whether VFIO runs in no-IOMMU mode; `None` when the mode cannot be
    /// read or a mount covers its parameter.
    fn vfio_no_iommu(&self) -> Option<bool>;
    /// [`Host::contiguous_memory`] of this host, which needs no environment.
    fn contiguous_memory(&self) -> io::Result<u64>;
    /// [`Host::soft_offline`] of this host, which needs no environment.
    fn soft_offline(&self) -> io::Result<Option<bool>>;
}

/// The native calls of the registration. A result is evidence the
/// registration acts on, so an implementation reports exactly what the
/// native layer returned. Native call errors carry the error number;
/// [`physical_addresses`](Self::physical_addresses) reports the failing page index.
pub(crate) trait DmaPort: PosturePort {
    fn iova_mode(&self) -> IovaMode;
    /// External memseg lists DPDK can still create.
    fn free_memseg_lists(&self) -> u32;
    /// The locked-memory ceiling for this process that an IOMMU mapping made
    /// by the calling thread is charged against; memory the process already
    /// locked counts against the same ceiling.
    fn memlock_limit(&self) -> u64;
    /// Pins every page of `va..va + len` at its frame in the process's
    /// table, where the table does not hold the range already, and tells
    /// whether this call pinned it. An error holds the error number.
    fn pin(&mut self, va: usize, len: usize) -> Result<bool, i32>;
    /// Ends the pin of `va..va + len`, for the caller whose own
    /// [`pin`](Self::pin) made it.
    fn unpin(&mut self, va: usize, len: usize);
    /// The physical address backing each of `pages` addresses `page` bytes
    /// apart from `va`. An error holds the index of the first address
    /// without one, or 0 when the lookup cannot start.
    fn physical_addresses(&self, va: usize, page: usize, pages: usize) -> Result<Vec<u64>, usize>;
    /// # Safety
    /// `va..va + len` is live hugepage memory of `page`-byte pages that stays
    /// mapped until [`extmem_unregister`](Self::extmem_unregister) succeeds,
    /// and `iovas` holds each page's IOVA.
    unsafe fn extmem_register(
        &mut self,
        va: usize,
        len: usize,
        iovas: &[u64],
        page: usize,
    ) -> Result<(), i32>;
    fn extmem_unregister(&mut self, va: usize, len: usize) -> Result<(), i32>;
    /// # Safety
    /// The range is registered as external memory and stays mapped until
    /// [`spdk_unregister`](Self::spdk_unregister) succeeds.
    unsafe fn spdk_register(&mut self, va: usize, len: usize) -> Result<(), i32>;
    fn spdk_unregister(&mut self, va: usize, len: usize) -> Result<(), i32>;
    /// # Safety
    /// The range is registered and stays mapped until
    /// [`container_unmap`](Self::container_unmap) succeeds.
    unsafe fn container_map(&mut self, va: usize, iova: u64, len: usize) -> Result<(), i32>;
    fn container_unmap(&mut self, va: usize, iova: u64, len: usize) -> Result<(), i32>;
    /// SPDK's IOVA for `va` and the contiguous length it translates, capped at `len`.
    fn spdk_translate(&self, va: usize, len: usize) -> Option<(u64, usize)>;
    /// Writes to `out[i]` the IOVA DPDK's external memseg table holds for
    /// `va + i * page`; `None` for an address outside external memory.
    fn dpdk_translations(&self, va: usize, page: usize, out: &mut [Option<u64>]);
}

/// The production [`DmaPort`]: the native calls of the initialized
/// environment. Four of its readers need no environment and read no state of
/// one, so a start calls them ahead of its environment's stage
/// ([`DmaObserved::read`]). [`guest_iommu`](PosturePort::guest_iommu) reads the
/// calling thread's mount table, by which no mount covers the kernel's
/// IOMMU class, and then that class's directory.
/// [`vfio_no_iommu`](PosturePort::vfio_no_iommu) reads that table as well,
/// by which no mount covers VFIO's module parameter
/// `enable_unsafe_noiommu_mode`, and then one byte of the parameter
/// ([`vfio_no_iommu_at`]). It calls no function of the native libraries,
/// so neither read of it, a start's ahead of its arena or the
/// registration's, writes a log line. Each cover is judged by the table
/// as that read found it, as the bind module's readers judge it
/// ([`Host::kernel`]), with that module's stated limit: a table that is
/// itself another file system's text is outside the guard. Neither read
/// sees a mount made behind its table's read, and the parameter's sees no
/// value the parameter takes behind it.
/// [`contiguous_memory`](PosturePort::contiguous_memory) and
/// [`soft_offline`](PosturePort::soft_offline) read the kernel's own entries
/// under `/proc`, each behind the same look at the mount table.
/// The other calls into DPDK and SPDK need the initialized environment.
pub(crate) struct NativeDma;

/// VFIO's module parameter for its no-IOMMU mode: the path the pinned
/// DPDK's `rte_vfio_noiommu_is_enabled` opens, its `VFIO_NOIOMMU_MODE`.
const VFIO_NO_IOMMU: &str = "/sys/module/vfio/parameters/enable_unsafe_noiommu_mode";

/// VFIO's no-IOMMU mode as the parameter at `path` reads, with the four
/// readings of the pinned DPDK's `rte_vfio_noiommu_is_enabled` and none of
/// its log lines. An absent parameter is the mode off. An open that fails
/// otherwise is no reading, and so is a read that gives no byte. Else the
/// mode is on for the byte `Y` and off for another byte. The function
/// looks for no mount: an absent parameter is the kernel's own absence
/// only at a path its caller has held to the mount table.
fn vfio_no_iommu_at(path: &Path) -> Option<bool> {
    let mut parameter = match File::open(path) {
        Ok(parameter) => parameter,
        Err(absent) if absent.raw_os_error() == Some(libc::ENOENT) => return Some(false),
        Err(_) => return None,
    };
    let mut byte = [0];
    match parameter.read(&mut byte) {
        Ok(1) => Some(byte == *b"Y"),
        _ => None,
    }
}

/// A DPDK result: zero, or -1 with the error number in `rte_errno`.
fn dpdk_status(rc: i32) -> Result<(), i32> {
    if rc == 0 {
        return Ok(());
    }
    // SAFETY: reads the calling thread's DPDK error number.
    Err(unsafe { sys::spdk_sys_rte_errno() })
}

/// A VFIO container result: zero, or -1 with the error in `errno` when the
/// ioctl failed or in `rte_errno` when DPDK refused first; [`vfio_call`]
/// cleared both before the call, so zero means neither recorded one.
fn vfio_status(rc: i32) -> Result<(), i32> {
    if rc == 0 {
        return Ok(());
    }
    let os = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
    // SAFETY: reads the calling thread's DPDK error number.
    Err(if os != 0 {
        os
    } else {
        unsafe { sys::spdk_sys_rte_errno() }
    })
}

fn clear_errors() {
    // SAFETY: writes the calling thread's `errno` and `rte_errno`.
    unsafe {
        *libc::__errno_location() = 0;
        sys::spdk_sys_rte_errno_clear();
    }
}

/// Runs one VFIO container call with `errno` and `rte_errno` cleared first,
/// so a failure's error number comes from this call, and decodes its result.
fn vfio_call(call: impl FnOnce() -> i32) -> Result<(), i32> {
    clear_errors();
    vfio_status(call())
}

/// An SPDK result: zero, or a negative error number.
fn spdk_status(rc: i32) -> Result<(), i32> {
    if rc == 0 { Ok(()) } else { Err(-rc) }
}

/// A translation, absent at the all-ones value DPDK and SPDK return for none.
fn iova(value: u64) -> Option<u64> {
    (value != u64::MAX).then_some(value)
}

/// The physical address of `va` from its `/proc/self/pagemap` entry. Bit 63
/// marks a present page and bits 0 to 54 hold its frame number, in units of
/// `base_page`. An absent page or a zero frame yields no address.
fn frame_address(entry: u64, va: usize, base_page: usize) -> Option<u64> {
    const PRESENT: u64 = 1 << 63;
    const FRAME: u64 = (1 << 55) - 1;
    let frame = entry & FRAME;
    if entry & PRESENT == 0 || frame == 0 {
        return None;
    }
    frame
        .checked_mul(base_page as u64)?
        .checked_add((va % base_page) as u64)
}

/// When the status read exceeds `STATUS_BYTES`, `thread_status` returns an empty string and `lock_limit` retains the
/// soft limit.
fn thread_status(source: impl std::io::Read) -> Vec<u8> {
    Host::bytes_within(source, STATUS_BYTES)
        .ok()
        .flatten()
        .unwrap_or_default()
}

/// The locked-memory ceiling VFIO enforces on a mapping thread with soft
/// `RLIMIT_MEMLOCK` `soft` and `/proc` status `status`. The kernel lifts the
/// ceiling when the thread holds `CAP_IPC_LOCK` effective in the initial user
/// namespace, which `initial_user_ns` reports; otherwise the soft limit applies.
fn lock_limit(soft: u64, status: &[u8], initial_user_ns: bool) -> u64 {
    const CAP_IPC_LOCK: u32 = 14;
    let ipc_lock = Host::status_field(status, "CapEff:")
        .and_then(|caps| u64::from_str_radix(caps.trim(), 16).ok())
        .is_some_and(|caps| caps & (1 << CAP_IPC_LOCK) != 0);
    if initial_user_ns && ipc_lock {
        u64::MAX
    } else {
        soft
    }
}

/// The segment of the memseg list `list` that holds `va`; null for a null
/// list or an address outside it.
///
/// # Safety
///
/// `list` is null or points into DPDK's memseg list table.
unsafe fn segment_in(list: *const sys::rte_memseg_list, va: usize) -> *const sys::rte_memseg {
    if list.is_null() {
        return std::ptr::null();
    }
    // SAFETY: `list` is non-null, so the caller's contract places it in
    // DPDK's list table; `rte_mem_virt2memseg` returns null for a `va`
    // outside the list.
    unsafe { sys::rte_mem_virt2memseg(va as *const c_void, list) }
}

impl PosturePort for Host {
    fn guest_iommu(&self) -> Option<bool> {
        Self::guest_iommu(self)
    }

    fn vfio_no_iommu(&self) -> Option<bool> {
        let parameter = self.sys.join(VFIO_NO_IOMMU.trim_start_matches("/sys/"));
        // An absent parameter is the kernel's own absence only where no mount covers its place.
        vfio_no_iommu_at(self.kernel(&parameter).ok()?)
    }

    fn contiguous_memory(&self) -> io::Result<u64> {
        Self::contiguous_memory(self)
    }

    fn soft_offline(&self) -> io::Result<Option<bool>> {
        Self::soft_offline(self)
    }
}

impl PosturePort for NativeDma {
    fn guest_iommu(&self) -> Option<bool> {
        PosturePort::guest_iommu(&Host::system())
    }

    fn vfio_no_iommu(&self) -> Option<bool> {
        PosturePort::vfio_no_iommu(&Host::system())
    }

    fn contiguous_memory(&self) -> io::Result<u64> {
        PosturePort::contiguous_memory(&Host::system())
    }

    fn soft_offline(&self) -> io::Result<Option<bool>> {
        PosturePort::soft_offline(&Host::system())
    }
}

impl DmaPort for NativeDma {
    fn iova_mode(&self) -> IovaMode {
        // SAFETY: reads EAL configuration.
        match unsafe { sys::rte_eal_iova_mode() } {
            sys::rte_iova_mode_RTE_IOVA_VA => IovaMode::Va,
            sys::rte_iova_mode_RTE_IOVA_PA => IovaMode::Pa,
            _ => IovaMode::Undecided,
        }
    }

    fn free_memseg_lists(&self) -> u32 {
        unsafe extern "C" fn count(_: *const sys::rte_memseg_list, arg: *mut c_void) -> i32 {
            // SAFETY: `arg` is the `u32` counter below, live for the walk.
            unsafe { *arg.cast::<u32>() += 1 };
            0
        }
        let mut used = 0u32;
        // SAFETY: the callback only increments the counter it is given.
        unsafe { sys::rte_memseg_list_walk(Some(count), (&raw mut used).cast()) };
        sys::RTE_MAX_MEMSEG_LISTS.saturating_sub(used)
    }

    fn memlock_limit(&self) -> u64 {
        let mut limit = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: writes the limit into `limit`.
        let soft = if unsafe { libc::getrlimit(libc::RLIMIT_MEMLOCK, &mut limit) } == 0 {
            limit.rlim_cur
        } else {
            0
        };
        let status = Host::regular("/proc/thread-self/status".as_ref())
            .map(thread_status)
            .unwrap_or_default();
        // The initial user namespace has the fixed proc inode number 0xEFFFFFFD.
        let initial_user_ns =
            fs::metadata("/proc/thread-self/ns/user").is_ok_and(|ns| ns.ino() == 0xEFFF_FFFD);
        lock_limit(soft, &status, initial_user_ns)
    }

    fn pin(&mut self, va: usize, len: usize) -> Result<bool, i32> {
        super::pin::arena(va, len)
    }

    fn unpin(&mut self, va: usize, len: usize) {
        super::pin::release(va, len);
    }

    fn physical_addresses(&self, va: usize, page: usize, pages: usize) -> Result<Vec<u64>, usize> {
        let (Ok(pagemap), Ok(base_page)) =
            (File::open("/proc/self/pagemap"), LinuxPlatform.page_size())
        else {
            return Err(0);
        };
        let fd = pagemap.as_raw_fd();
        (0..pages)
            .map(|index| {
                let va = va + index * page;
                // The page map holds one 8-byte entry per base page.
                let offset = (va / base_page * size_of::<u64>()) as i64;
                let mut entry = 0u64;
                // SAFETY: `entry` is a live 8-byte buffer the read fills, and `fd` is the open page map.
                let read =
                    unsafe { libc::pread64(fd, (&raw mut entry).cast(), size_of::<u64>(), offset) };
                if read != size_of::<u64>() as isize {
                    return Err(index);
                }
                frame_address(entry, va, base_page).ok_or(index)
            })
            .collect()
    }

    unsafe fn extmem_register(
        &mut self,
        va: usize,
        len: usize,
        iovas: &[u64],
        page: usize,
    ) -> Result<(), i32> {
        let pages = u32::try_from(iovas.len()).map_err(|_| libc::E2BIG)?;
        // SAFETY: the caller's contract; DPDK copies the IOVA table.
        dpdk_status(unsafe {
            sys::rte_extmem_register(
                va as *mut c_void,
                len,
                iovas.as_ptr().cast_mut(),
                pages,
                page,
            )
        })
    }

    fn extmem_unregister(&mut self, va: usize, len: usize) -> Result<(), i32> {
        // SAFETY: DPDK reads and edits only its own memseg tables and never dereferences the range.
        dpdk_status(unsafe { sys::rte_extmem_unregister(va as *mut c_void, len) })
    }

    unsafe fn spdk_register(&mut self, va: usize, len: usize) -> Result<(), i32> {
        // SAFETY: the caller's contract.
        spdk_status(unsafe { sys::spdk_mem_register(va as *mut c_void, len) })
    }

    fn spdk_unregister(&mut self, va: usize, len: usize) -> Result<(), i32> {
        // SAFETY: SPDK edits only its own translation maps and never dereferences the range.
        spdk_status(unsafe { sys::spdk_mem_unregister(va as *mut c_void, len) })
    }

    unsafe fn container_map(&mut self, va: usize, iova: u64, len: usize) -> Result<(), i32> {
        // SAFETY: the caller's contract.
        vfio_call(|| unsafe {
            sys::rte_vfio_container_dma_map(
                sys::RTE_VFIO_DEFAULT_CONTAINER_FD,
                va as u64,
                iova,
                len as u64,
            )
        })
    }

    fn container_unmap(&mut self, va: usize, iova: u64, len: usize) -> Result<(), i32> {
        // SAFETY: the unmap edits only the IOMMU's page tables and never dereferences the range.
        vfio_call(|| unsafe {
            sys::rte_vfio_container_dma_unmap(
                sys::RTE_VFIO_DEFAULT_CONTAINER_FD,
                va as u64,
                iova,
                len as u64,
            )
        })
    }

    fn spdk_translate(&self, va: usize, len: usize) -> Option<(u64, usize)> {
        let mut size = len as u64;
        // SAFETY: reads SPDK's translation map.
        iova(unsafe { sys::spdk_vtophys(va as *const c_void, &mut size) })
            .map(|iova| (iova, usize::try_from(size).unwrap_or(0)))
    }

    fn dpdk_translations(&self, va: usize, page: usize, out: &mut [Option<u64>]) {
        // DPDK reserves each internal memseg list's address range, and each
        // external list is one arena registration over that arena's own
        // mapping, so a list holding a segment for `at` is the list
        // `rte_mem_virt2memseg_list` returns for `at`.
        let (mut list, mut external) = (std::ptr::null(), false);
        let mut at = va;
        for slot in out {
            // SAFETY: `list` is null or a list `rte_mem_virt2memseg_list`
            // returned, which stays in DPDK's list table until the
            // environment finishes and so meets `segment_in`'s contract on
            // every iteration; a non-null segment points into its list's
            // segment array, which stays in place while the range is
            // registered; the packed segment's fields are read unaligned.
            *slot = unsafe {
                let mut segment = segment_in(list, at);
                if segment.is_null() {
                    list = sys::rte_mem_virt2memseg_list(at as *const c_void);
                    external = list.as_ref().is_some_and(|list| list.external != 0);
                    segment = segment_in(list, at);
                }
                match segment.as_ref() {
                    Some(segment) if external => {
                        let base =
                            std::ptr::addr_of!(segment.__bindgen_anon_1.addr_64).read_unaligned();
                        let iova = std::ptr::addr_of!(segment.iova).read_unaligned();
                        (at as u64)
                            .checked_sub(base)
                            .and_then(|offset| iova.checked_add(offset))
                    }
                    _ => None,
                }
            };
            at = at.wrapping_add(page);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::os::fd::AsRawFd;

    use super::*;

    fn errno() -> i32 {
        // SAFETY: reads the calling thread's `errno`.
        unsafe { *libc::__errno_location() }
    }

    fn set_errno(code: i32) {
        // SAFETY: writes the calling thread's `errno`.
        unsafe { *libc::__errno_location() = code };
    }

    fn rte_errno() -> i32 {
        // SAFETY: reads the calling thread's DPDK error number.
        unsafe { sys::spdk_sys_rte_errno() }
    }

    /// Makes DPDK record `EINVAL` in this thread's `rte_errno`: external
    /// memory refuses a null, empty range before it reads any EAL state.
    fn set_rte_errno() {
        // SAFETY: a null, empty range fails DPDK's argument check.
        assert_eq!(
            unsafe { sys::rte_extmem_unregister(std::ptr::null_mut(), 0) },
            -1
        );
        assert_eq!(rte_errno(), libc::EINVAL);
    }

    fn clear_rte_errno() {
        // SAFETY: writes the calling thread's `rte_errno`.
        unsafe { sys::spdk_sys_rte_errno_clear() };
    }

    /// Runs `f` with stale `errno` and `rte_errno`, then restores the
    /// caller's `errno` and leaves `rte_errno` clear, as before the seeding.
    fn with_stale_errors<T>(f: impl FnOnce() -> T) -> T {
        let saved = errno();
        clear_rte_errno();
        set_rte_errno();
        set_errno(libc::EINTR);
        assert_eq!((errno(), rte_errno()), (libc::EINTR, libc::EINVAL));
        let out = f();
        set_errno(saved);
        clear_rte_errno();
        out
    }

    #[test]
    fn the_vfio_wrapper_clears_both_errors_before_the_call_and_prefers_the_os_error() {
        let entered = |result: i32, os: i32, dpdk: bool| {
            with_stale_errors(|| {
                let mut seen = None;
                let outcome = vfio_call(|| {
                    seen = Some((errno(), rte_errno()));
                    if dpdk {
                        set_rte_errno();
                    }
                    set_errno(os);
                    result
                });
                (seen, outcome)
            })
        };
        let clear = Some((0, 0));
        assert_eq!(entered(0, 0, false), (clear, Ok(())));
        assert_eq!(entered(0, libc::EIO, true), (clear, Ok(())));
        assert_eq!(entered(-1, libc::EBADF, true), (clear, Err(libc::EBADF)));
        assert_eq!(entered(-1, 0, true), (clear, Err(libc::EINVAL)));
        assert_eq!(
            entered(-1, 0, false),
            (clear, Err(0)),
            "a failure that recorded neither error reports zero, which the registration reports as no code"
        );
        assert_eq!(rte_errno(), 0);
        // SAFETY: the range is empty, so the map names no memory that would have to stay
        // registered or mapped.
        let map = || unsafe { NativeDma.container_map(0, 0, 0) };
        let unmap = || NativeDma.container_unmap(0, 0, 0);
        assert_eq!(
            [with_stale_errors(unmap), with_stale_errors(map)],
            [Err(libc::EINVAL); 2],
            "the production calls clear the stale errno, so DPDK's refusal of an empty range reports rte_errno"
        );
        let saved = errno();
        clear_rte_errno();
        set_errno(0);
        assert_eq!((errno(), rte_errno()), (0, 0));
        let clean_unmap = unmap();
        clear_rte_errno();
        set_errno(0);
        let clean_map = map();
        set_errno(saved);
        clear_rte_errno();
        assert_eq!(
            [clean_unmap, clean_map],
            [Err(libc::EINVAL); 2],
            "with both errors clear at entry the same refusals report the same rte_errno"
        );
    }

    #[test]
    fn a_real_ioctl_refusal_reports_enotty_and_the_test_restores_its_errors() {
        let null = std::fs::File::open("/dev/null").unwrap();
        let saved = errno();
        let refused = with_stale_errors(|| {
            vfio_call(|| {
                // SAFETY: `null` is an open descriptor this test owns, and
                // `/dev/null` answers `FIONREAD` with ENOTTY before the
                // kernel reads the argument.
                unsafe {
                    libc::ioctl(
                        null.as_raw_fd(),
                        libc::FIONREAD,
                        std::ptr::null_mut::<i32>(),
                    )
                }
            })
        });
        assert_eq!(refused, Err(libc::ENOTTY));
        assert_eq!((errno(), rte_errno()), (saved, 0));
    }

    #[test]
    fn dpdk_and_spdk_results_decode_their_own_error_domains() {
        let saved = errno();
        assert_eq!(dpdk_status(0), Ok(()));
        set_errno(libc::EBADF);
        assert_eq!(
            NativeDma.extmem_unregister(0, 0),
            Err(libc::EINVAL),
            "the DPDK wrapper reports rte_errno over a stale errno"
        );
        clear_rte_errno();
        set_errno(saved);
        assert_eq!(spdk_status(0), Ok(()));
        assert_eq!(spdk_status(-libc::ENOMEM), Err(libc::ENOMEM));
        assert_eq!(spdk_status(-libc::EBUSY), Err(libc::EBUSY));
    }

    /// A registration gives a device frames on one posture alone, by the
    /// rule's one no-IOMMU row: no guest IOMMU unit, with VFIO in its
    /// no-IOMMU mode. A guest IOMMU unit rules the row out whatever VFIO
    /// reads, and so does VFIO in another mode whatever the class reads.
    /// Every other posture lacks a reading that would decide, and reads as
    /// unread: the three in which the missing reading could be the row's.
    #[test]
    fn a_posture_gives_frames_gives_none_or_is_unread_by_the_rule_s_one_no_iommu_row() {
        let rows = [
            (Some(false), Some(true), Some(true)),
            (Some(false), Some(false), Some(false)),
            (Some(true), Some(true), Some(false)),
            (Some(true), Some(false), Some(false)),
            (Some(true), None, Some(false)),
            (None, Some(false), Some(false)),
            (Some(false), None, None),
            (None, Some(true), None),
            (None, None, None),
        ];
        for (guest_iommu, vfio_no_iommu, frames) in rows {
            let observed = DmaObserved {
                guest_iommu,
                vfio_no_iommu,
                movable: None,
            };
            assert_eq!(observed.frames(), frames, "{observed:?}");
            let admits = DmaMode::select(
                IovaMode::Pa,
                guest_iommu.unwrap_or(false),
                vfio_no_iommu,
                DmaPolicy {
                    allow_no_iommu: true,
                },
            );
            let row = guest_iommu == Some(false) && admits == Some(DmaMode::NoIommu);
            assert_eq!(frames == Some(true), row, "{observed:?}");
        }
    }

    const BASE_PAGE: usize = 4096;
    const PRESENT: u64 = 1 << 63;

    #[test]
    fn a_present_entry_yields_its_frame_plus_the_offset_in_the_page() {
        assert_eq!(
            frame_address(PRESENT | 0x1234, 0x7f00_0000_0000, BASE_PAGE),
            Some(0x1234 * 4096)
        );
        assert_eq!(
            frame_address(PRESENT | 0x1234, 0x7f00_0000_0010, BASE_PAGE),
            Some(0x1234 * 4096 + 0x10)
        );
    }

    #[test]
    fn flag_bits_above_the_frame_number_do_not_change_the_address() {
        let flags = PRESENT | (1 << 61) | (1 << 56) | (1 << 55);
        assert_eq!(frame_address(flags | 0x40, 0, BASE_PAGE), Some(0x40 * 4096));
    }

    #[test]
    fn an_absent_page_or_a_zero_frame_has_no_address() {
        assert_eq!(frame_address(0x1234, 0, BASE_PAGE), None);
        assert_eq!(frame_address((1 << 62) | 0x1234, 0, BASE_PAGE), None);
        assert_eq!(frame_address(PRESENT, 0, BASE_PAGE), None);
    }

    /// With the privilege to read frame numbers, every queried page's page-map
    /// address is present, nonzero and equal to DPDK's translation, which
    /// maps DPDK's all-ones answer to `None` so a missing translation fails
    /// the comparison; the test prints the positive count the prerequisites
    /// role's witness requires.
    #[test]
    #[ignore = "needs root, which exposes physical frame numbers in /proc/self/pagemap"]
    fn privileged_page_map_addresses_are_present_and_match_dpdk() {
        const PAGES: usize = 4;
        let buffer = vec![1u8; (PAGES + 1) * BASE_PAGE];
        let mut physical = Vec::new();
        // Two starting offsets 101 bytes short of one page apart, so the queried addresses fall at different in-page offsets.
        for offset in [100, BASE_PAGE - 1] {
            let va = buffer.as_ptr().addr() + offset;
            physical = NativeDma
                .physical_addresses(va, BASE_PAGE, PAGES)
                .unwrap_or_else(|page| {
                    panic!(
                        "page {page} at offset {offset} has no present, nonzero page-map address"
                    )
                });
            for (index, address) in physical.iter().enumerate() {
                let page = (va + index * BASE_PAGE) as *const c_void;
                // SAFETY: `rte_mem_virt2phy` reads this process's page map for `page` without dereferencing it, and `page` lies inside the live `buffer`.
                let native = iova(unsafe { sys::rte_mem_virt2phy(page) });
                assert_eq!(native, Some(*address), "page {index} at offset {offset}");
            }
        }
        eprintln!(
            "observe: physical-query {} pages present nonzero and equal to rte_mem_virt2phy",
            physical.len()
        );
    }

    #[test]
    fn page_map_addresses_match_dpdk_for_every_page() {
        const PAGES: usize = 4;
        let buffer = vec![1u8; (PAGES + 1) * BASE_PAGE];
        let va = buffer.as_ptr().addr() + 100;
        let dpdk: Option<Vec<u64>> = (0..PAGES)
            .map(|index| {
                let page = (va + index * BASE_PAGE) as *const c_void;
                // SAFETY: `page` points into `buffer`, which stays allocated for the call.
                iova(unsafe { sys::rte_mem_virt2phy(page) })
            })
            .collect();
        assert_eq!(
            NativeDma.physical_addresses(va, BASE_PAGE, PAGES).ok(),
            dpdk
        );
    }

    /// A status with the given effective capability set, as `/proc` formats it.
    fn status(caps: u64) -> String {
        format!(
            "Name:\tcache\nCapInh:\t0000000000000000\nCapEff:\t{caps:016x}\nCapBnd:\t000001ffffffffff\n"
        )
    }

    #[test]
    fn an_effective_ipc_lock_capability_lifts_the_lock_limit() {
        assert_eq!(
            lock_limit(8 << 20, status(1 << 14).as_bytes(), true),
            u64::MAX
        );
        assert_eq!(
            lock_limit(8 << 20, status(0x1ff_ffff_ffff).as_bytes(), true),
            u64::MAX
        );
    }

    #[test]
    fn without_ipc_lock_the_soft_limit_bounds_locked_memory() {
        assert_eq!(
            lock_limit(8 << 20, status(!(1 << 14)).as_bytes(), true),
            8 << 20
        );
        assert_eq!(lock_limit(8 << 20, b"", true), 8 << 20);
        assert_eq!(lock_limit(8 << 20, b"CapEff:\tnot-hex\n", true), 8 << 20);
    }

    #[test]
    fn a_thread_status_with_65536_ten_digit_groups_ahead_of_capeff_reads_the_capability() {
        let groups = vec!["4294967295"; 65536].join(" ");
        let status = format!(
            "Name:\tcache\nGroups:\t{groups} \nCapInh:\t0000000000000000\nCapEff:\t{:016x}\n",
            1u64 << 14
        );
        assert!(status.len() > 720_896 && status.len() < 1 << 20);
        assert_eq!(thread_status(status.as_bytes()), status.as_bytes());
        assert_eq!(
            lock_limit(8 << 20, &thread_status(status.as_bytes()), true),
            u64::MAX
        );
    }

    #[test]
    fn a_thread_status_one_byte_past_its_bound_keeps_the_soft_limit() {
        let status = status(1 << 14);
        let fits = format!("{status}{}", " ".repeat((1 << 20) - status.len()));
        assert_eq!(thread_status(fits.as_bytes()), fits.as_bytes());
        assert_eq!(
            lock_limit(8 << 20, &thread_status(fits.as_bytes()), true),
            u64::MAX
        );
        let oversized = format!("{fits} ");
        assert_eq!(thread_status(oversized.as_bytes()), b"");
        assert_eq!(
            lock_limit(8 << 20, &thread_status(oversized.as_bytes()), true),
            8 << 20
        );
    }

    #[test]
    fn a_thread_status_whose_name_holds_bytes_outside_utf8_reads_the_capability() {
        let mut named = b"Name:\tcache\xff\xfe\n".to_vec();
        named.extend_from_slice(status(1 << 14).as_bytes());
        assert!(std::str::from_utf8(&named).is_err());
        assert_eq!(thread_status(&named[..]), named);
        assert_eq!(
            lock_limit(8 << 20, &thread_status(&named[..]), true),
            u64::MAX
        );
        let mut unheld = b"Name:\tcache\xff\n".to_vec();
        unheld.extend_from_slice(status(0).as_bytes());
        assert_eq!(lock_limit(8 << 20, &unheld, true), 8 << 20);
        let torn = b"Name:\tcache\nCapEff:\t0000000000004000\xff\n";
        assert_eq!(lock_limit(8 << 20, torn, true), 8 << 20);
    }

    #[test]
    fn ipc_lock_in_a_child_user_namespace_keeps_the_soft_limit() {
        assert_eq!(
            lock_limit(8 << 20, status(1 << 14).as_bytes(), false),
            8 << 20
        );
    }

    /// The reader of VFIO's parameter gives the readings of the pinned
    /// DPDK's `rte_vfio_noiommu_is_enabled`, each row's value by that
    /// function's source: the byte `Y` is the mode on and another byte the
    /// mode off; an absent parameter is the mode off; a parameter that
    /// gives no byte is no reading, an empty file by its end and a
    /// directory by its refused read; and an open that fails other than as
    /// absent, here below a file, is no reading.
    ///
    /// The case rejects a reader that takes a failed open as the mode off:
    /// the entry below a file then reads `Some(false)`. It rejects one that
    /// takes a read with no byte as the mode off the same way, at the
    /// empty file.
    #[test]
    fn the_parameter_s_reader_gives_the_pinned_dpdk_reader_s_readings() {
        let base = crate::bind::fixture::temp_base();
        let dir = crate::scratch::own_dir(&base, "vfio-parameter", 0o700);
        let file = |name: &str, content: &str| {
            let path = dir.join(name);
            fs::write(&path, content).unwrap();
            path
        };
        let rows = [
            ("the byte Y", file("on", "Y\n"), Some(true)),
            ("another byte", file("off", "N\n"), Some(false)),
            ("an absent parameter", dir.join("absent"), Some(false)),
            ("an empty file", file("empty", ""), None),
            ("a directory", dir.clone(), None),
            ("an entry below a file", dir.join("on/below"), None),
        ];
        for (row, path, reading) in rows {
            assert_eq!(vfio_no_iommu_at(&path), reading, "{row}");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    /// The port's read of VFIO's parameter holds the parameter's path to
    /// the calling thread's mount table ahead of the parameter. Each row is
    /// a scratch host of its own, whose table lists a root, a `proc` and a
    /// whole `sysfs`. The value `Y` with no further mount reads as the mode
    /// on, and the same value beneath a mount over the parameters'
    /// directory, or over the parameter, gives no reading. A host with no
    /// module, and so no directory, reads as the mode off. So does the
    /// directory with no parameter in it and no further mount, and the
    /// same directory beneath a mount over it gives no reading. A mount
    /// beside the directory, on a directory that the row's host holds,
    /// changes neither reading. A table that is absent, holds a record cut
    /// short or lists one mount ID twice gives no reading, over the host
    /// with no module and over the directory with no parameter alike.
    ///
    /// Where a row's host holds the parameter, the fixture's watch
    /// ([`data_opened`](crate::bind::fixture::data_opened)) tells whether
    /// the port's call opened it: with no further mount and with one beside
    /// the directory it did, and beneath a mount it did not.
    ///
    /// The case rejects a reader that opens the parameter with no look at
    /// the mount table: beneath a mount it reads `Some(true)` for the value
    /// and `Some(false)` for the directory with no parameter, and it reads
    /// `Some(false)` under each of the three tables. It rejects a reader
    /// that refuses every mount below `sys`: the mount beside the directory
    /// then gives no reading. It rejects a reader that takes a missing
    /// module's directory as the mode off ahead of its look at the table:
    /// over the host with no module it reads `Some(false)` under each of
    /// the three tables. It rejects a reader that opens the parameter
    /// first and judges its path second: beneath a mount it gives no
    /// reading, and the watch shows its open.
    #[test]
    fn a_mount_over_vfio_s_parameter_or_a_table_that_fails_gives_no_reading_of_it() {
        use super::super::{dataplane_tests, frame_held_tests};
        use crate::bind::fixture::data_opened;
        /// What a row's host holds at the parameter's place: nothing, the parameters' directory with no parameter in it, or the parameter with its text.
        #[derive(Clone, Copy)]
        enum Held {
            Nothing,
            Directory,
            Value(&'static str),
        }
        const DIRECTORY: &str = "40 22 0:40 / /sys/module/vfio/parameters rw - tmpfs tmpfs rw\n";
        const PARAMETER: &str = "40 22 0:40 / /sys/module/vfio/parameters/enable_unsafe_noiommu_mode rw - tmpfs tmpfs rw\n";
        const BESIDE: &str = "40 22 0:40 / /sys/module/vfio/holders rw - tmpfs tmpfs rw\n";
        /// A row's further mount: the step that takes the row's host there from its plain table.
        type Mount = fn(&Host);
        let none: Mount = |_| {};
        let over_directory: Mount = |host| frame_held_tests::mounted(host, DIRECTORY);
        let over_parameter: Mount = |host| frame_held_tests::mounted(host, PARAMETER);
        let beside: Mount = |host| {
            let holders = host.sys.join("module/vfio/holders");
            fs::create_dir_all(&holders).unwrap();
            assert!(
                holders.is_dir(),
                "premise: the mount beside stands on a directory of its host"
            );
            frame_held_tests::mounted(host, BESIDE);
        };
        // The port's reading over a host that holds `held` and took `step`, and, where that host holds the parameter, whether the port's call opened it.
        let read = |held: Held, step: &dyn Fn(&Host)| {
            let (host, root) = dataplane_tests::host();
            let parameter = host.sys.join(VFIO_NO_IOMMU.trim_start_matches("/sys/"));
            if !matches!(held, Held::Nothing) {
                fs::create_dir_all(parameter.parent().unwrap()).unwrap();
            }
            if let Held::Value(value) = held {
                fs::write(&parameter, value).unwrap();
            }
            step(&host);
            let mut reading = None;
            let mut port = || reading = PosturePort::vfio_no_iommu(&host);
            let opened = match held {
                Held::Value(_) => Some(data_opened(&parameter, port)),
                Held::Nothing | Held::Directory => {
                    port();
                    None
                }
            };
            let _ = fs::remove_dir_all(root);
            (reading, opened)
        };
        let on = Held::Value("Y\n");
        let (opened, unopened, unwatched) = (Some(true), Some(false), None);
        let (no_module, no_parameter) = ("no module", "the directory with no parameter");
        let rows = [
            ("the value Y", on, none, (Some(true), opened)),
            (
                "the value Y beneath a mount over the directory",
                on,
                over_directory,
                (None, unopened),
            ),
            (
                "the value Y beneath a mount over the parameter",
                on,
                over_parameter,
                (None, unopened),
            ),
            (
                "the value Y and a mount beside the directory",
                on,
                beside,
                (Some(true), opened),
            ),
            (no_module, Held::Nothing, none, (Some(false), unwatched)),
            (
                no_parameter,
                Held::Directory,
                none,
                (Some(false), unwatched),
            ),
            (
                "the directory with no parameter beneath a mount over it",
                Held::Directory,
                over_directory,
                (None, unwatched),
            ),
            (
                "the directory with no parameter and a mount beside it",
                Held::Directory,
                beside,
                (Some(false), unwatched),
            ),
        ];
        let seen = rows.map(|(row, held, mount, _)| (row, read(held, &mount)));
        let unread = dataplane_tests::UNSHOWN.map(|(table, _, step)| {
            let over = |held| read(held, &step).0;
            let module = (no_module, over(Held::Nothing));
            (table, module, (no_parameter, over(Held::Directory)))
        });
        let required = rows.map(|(row, _, _, reading)| (row, reading));
        let no_reading = dataplane_tests::UNSHOWN
            .map(|(table, _, _)| (table, (no_module, None), (no_parameter, None)));
        assert_eq!((seen, unread), (required, no_reading));
    }

    /// On the host's own parameter the port reads by what the bind module's
    /// judgment says of the parameter's path. Where the judgment admits the
    /// path, the port reads what the pinned DPDK's reader returns for the
    /// parameter, which needs no environment: on a host with no VFIO module
    /// both read an absent parameter, the mode off. Where it refuses the
    /// path, as under a mount over the parameter or a mount table that
    /// cannot be read or fails its check, the port gives no reading, and
    /// the case calls DPDK's reader on no path that the judgment refused.
    /// The case prints the arm it ran.
    #[test]
    fn the_parameter_s_reader_reads_the_host_s_parameter_as_dpdk_s_reader_does() {
        let (arm, reading) = match Host::system().kernel(Path::new(VFIO_NO_IOMMU)) {
            Ok(_) => {
                // SAFETY: the call takes no argument and reads one byte of a module parameter and no state of the EAL.
                let dpdk = match unsafe { sys::rte_vfio_noiommu_is_enabled() } {
                    0 => Some(false),
                    1 => Some(true),
                    _ => None,
                };
                ("the judgment admits the path: DPDK's reading", dpdk)
            }
            Err(_) => ("the judgment refuses the path: no reading", None),
        };
        eprintln!("observe: the host's parameter: {arm}");
        assert_eq!(NativeDma.vfio_no_iommu(), reading, "{arm}");
    }

    /// The production port reads this host's own two settings: the areas' size as the text of `/proc/meminfo` states
    /// it, and the switch as its entry reads. A port that answers a constant fails on a host of the other value.
    #[test]
    fn the_production_port_reads_the_host_s_contiguous_memory_and_its_soft_offline_switch() {
        let meminfo = fs::read_to_string("/proc/meminfo").unwrap();
        let line = meminfo
            .lines()
            .find_map(|line| line.strip_prefix("CmaTotal:"));
        let kib = line.map_or(0, |line| {
            line.trim().trim_end_matches(" kB").parse::<u64>().unwrap()
        });
        assert_eq!(NativeDma.contiguous_memory().unwrap(), kib * 1024);
        let vm = std::path::Path::new("/proc/sys/vm");
        let switch = match fs::read_to_string(vm.join("enable_soft_offline")) {
            Ok(text) => Some(text.trim() == "1"),
            Err(_) if vm.join("memory_failure_recovery").exists() => None,
            Err(_) => Some(false),
        };
        assert_eq!(NativeDma.soft_offline().unwrap(), switch);
    }

    #[test]
    fn one_place_registers_memory_with_the_native_libraries_and_none_sends_a_raw_command() {
        fn sources(dir: &std::path::Path, found: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let entry = entry.unwrap();
                let kind = entry.file_type().unwrap();
                if kind.is_dir() {
                    sources(&entry.path(), found);
                } else if kind.is_file() && entry.path().extension().is_some_and(|rs| rs == "rs") {
                    found.push(std::fs::read_to_string(entry.path()).unwrap());
                }
            }
        }
        let mut found = Vec::new();
        sources(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut found,
        );
        let calls = |name: &str| {
            let call = format!("sys::{name}(");
            found
                .iter()
                .map(|text| text.matches(&call).count())
                .sum::<usize>()
        };
        // The arena is the one region a start registers, so a held arena file covers every registered byte.
        for registers in ["rte_extmem_register", "spdk_mem_register"] {
            assert_eq!(calls(registers), 1, "{registers}");
        }
        // Each of these hands a device the caller's own buffer or one more region.
        for hands_over in [
            "rte_extmem_attach",
            "rte_malloc_heap_memory_add",
            "rte_dev_dma_map",
            "spdk_nvme_ctrlr_cmd_admin_raw",
            "spdk_nvme_ctrlr_cmd_io_raw",
            "spdk_nvme_ctrlr_cmd_io_raw_with_md",
            "spdk_nvme_ctrlr_io_cmd_raw_no_payload_build",
            "spdk_nvme_ctrlr_cmd_security_send",
            "spdk_nvme_ctrlr_cmd_security_receive",
        ] {
            assert_eq!(calls(hands_over), 0, "{hands_over}");
        }
    }
}
