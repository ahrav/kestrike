//! The process's one SPDK and DPDK environment.
//!
//! [`Environment::initialize`] runs the pre-init hooks, then SPDK's
//! environment init (which initializes DPDK's EAL), then DPDK's timer
//! subsystem, and checks that the calling thread runs as the configured
//! core. The native log of initialization, which carries each device
//! driver's probe report, is captured and kept, then echoed to the stream
//! the native libraries log to, or handed to a caller that keeps it in
//! place of that echo. The first pre-init hook sets up that stream's
//! destination (the `log` module beside this one), which takes a line
//! without a wait, so no native call of an initialization and no later one
//! writes a log line to the process's error stream on its own thread. The exception is an initialization under a hold of the native log: it builds no destination, and behind it a line SPDK logs outside the hold is still written to the error stream on the thread that logs it (the `log` module states what such a process has). [`Environment::finish`] refuses while a registration made through
//! the environment is live, then finalizes the timers and the environment
//! under the caller's watchdog. A refusal returns the live environment; a
//! watchdog expiry after the timer finalizer returns a [`Contained`] value
//! whose one operation is drop. The first `initialize` past configuration
//! checks latches the process, so every later `initialize` that passes
//! configuration checks returns `AlreadyInitialized`, whatever the earlier
//! outcome. A [`Reservation`] sets the same latch ahead of the
//! initialization it admits, and clears it again where it is dropped
//! unspent.

use std::ffi::CString;
use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use spdk_sys as sys;

use super::pin::{PinError, PinStep};
use super::watchdog::{Disarm, Watchdog};
use crate::bind::HeldStart;

/// Runs before SPDK's environment init, in order. The native log's
/// destination is set up first, ahead of every native call that can log.
/// Mempool ops register next, before any pool exists, because a pool
/// resolves its ops by name when it is created and cannot change them
/// afterward.
const PRE_INIT: &[fn() -> Result<(), i32>] =
    &[super::log::install, super::mempool::register, keep_pages];

fn keep_pages() -> Result<(), i32> {
    match sys::spdk_sys_keep_pages() {
        0 => Ok(()),
        rc => Err(rc),
    }
}

/// A PCI address, `domain:bus:device.function`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PciAddress {
    pub domain: u32,
    pub bus: u8,
    pub device: u8,
    pub function: u8,
}

/// What the environment may use. `allowed` lists the only PCI devices the
/// process may attach; with none, PCI is disabled. DPDK's native
/// allocations draw from the hugepages under `hugepage_dir`, the host's pool
/// that every owner process shares; a process's native use grows until that
/// pool is exhausted.
#[derive(Debug, Clone)]
pub struct EnvConfig<'a> {
    /// The core of the thread that initializes and owns the environment.
    pub core: u32,
    pub hugepage_dir: &'a Path,
    pub allowed: &'a [PciAddress],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Files {
    Unlinked,
    Named,
}

/// Every initialization uses `placed` to select its hugepage directory. For `held: None`, `placed` checks that `config.hugepage_dir` can form a C string, then returns the resolved path from [`apart`](crate::bind::apart). For `Some(held)`, `placed` uses `held.directory()`.
pub(crate) fn placed(
    config: &EnvConfig<'_>,
    held: Option<&HeldStart>,
) -> Result<(PathBuf, Files), EnvError> {
    match held.map(HeldStart::directory) {
        None => {
            hugedir(config.hugepage_dir).ok_or(EnvError::Config)?;
            match crate::bind::apart(config.hugepage_dir) {
                Ok(resolved) => Ok((resolved, Files::Unlinked)),
                Err(refused) => Err(EnvError::Directory(refused.to_string())),
            }
        }
        Some(Ok(made)) => Ok((made.path().to_owned(), Files::Named)),
        Some(Err(_)) => Err(EnvError::Config),
    }
}

/// A refused or failed initialization.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnvError {
    /// The process already initialized an environment, live, failed or
    /// finished, or a start that has yet to initialize holds the latch by
    /// its reservation. Such a start may give the latch back, so the
    /// refusal is final only once an initialization spent the latch.
    AlreadyInitialized,
    /// The hugepage directory is invalid UTF-8 or contains a NUL byte, or
    /// `core` is at least `RTE_MAX_LCORE`.
    Config,
    /// For an unheld start, directory resolution failed or the resolved path names a held start's directory or
    /// one of its descendants.
    Directory(String),
    /// When the caller requests the native log, capture stream failure aborts initialization before the first
    /// native step.
    Capture,
    /// A pre-init hook failed with this code; SPDK's environment init never ran.
    PreInit(i32),
    /// The pin of device memory refused. Ahead of SPDK's environment init,
    /// which then never ran: the host's posture could not be read
    /// ([`PinStep::Posture`], ahead of the latch, which stays as it was), or
    /// the ring or the EAL's page hold failed. Behind it
    /// ([`PinStep::Page`]): the pin refused a page the EAL mapped. Where the
    /// init had returned 0 the environment stays live with its timers not
    /// initialized, and no finalizer ran.
    Pin(PinError),
    /// SPDK's environment init failed with this code.
    Init(i32),
    Unprobed {
        code: i32,
        words: String,
    },
    /// The timer subsystem failed with this code, behind an environment
    /// init that returned 0; the environment was finalized. Its finalizer
    /// detaches, resets and stops no function that the init's probe
    /// enabled, and behind it no buffer whose address the probe
    /// programmed is freed or loses its mapping, as this module's
    /// `Finalizer` states from the pinned native sources: such a
    /// function stands as the probe left it, for its holder to stop.
    Timers(i32),
    /// The calling thread is not the configured core, behind an
    /// environment init that returned 0; the timers and the environment
    /// were finalized. As for [`Timers`](Self::Timers), the two
    /// finalizers leave a function that the probe enabled as it stood.
    Core {
        expected: u32,
        found: u32,
    },
}

impl EnvError {
    /// Whether the refusal came at or behind the call of the native initialization, whose bus probe maps each allowed device of a driver registered by then and turns its bus mastering on: `Init`, `Timers` and `Core`. `Timers` and `Core` stand behind an initialization that returned 0, so its probe ran, and behind the finalizers that their way out ran, which stop no function: what the probe enabled stands enabled behind them. `Init` stands for a captured log that is empty or that holds the bus's call of a driver for an allowed device, and for a start that is allowed no device. `Unprobed` stands for every other failed initialization. Every other refusal returns ahead of that call, with no device touched.
    pub fn probed(&self) -> bool {
        match self {
            Self::AlreadyInitialized
            | Self::Config
            | Self::Directory(_)
            | Self::Capture
            | Self::PreInit(_)
            | Self::Unprobed { .. } => false,
            Self::Pin(refused) => refused.step == PinStep::Page,
            Self::Init(_) | Self::Timers(_) | Self::Core { .. } => true,
        }
    }
}

/// The hugepage directory as the C string the native initialization takes, or `None` for a path that is no UTF-8 or holds a NUL byte, which the initialization refuses as [`EnvError::Config`] ahead of its first step. A caller that refuses a configuration ahead of the environment's stage asks this same question and copies no rule of the encoding.
pub(crate) fn hugedir(path: &Path) -> Option<CString> {
    path.to_str().and_then(|dir| CString::new(dir).ok())
}

/// A finish that stopped short of finalizing the environment, or whose
/// watchdog had expired when the environment finalizer returned. A refusal
/// returns the environment live and unchanged, and a later finish with no
/// live registration, under an unexpired watchdog, completes it.
#[derive(Debug)]
pub enum Unfinished {
    /// Refused before either finalizer: this many registrations made through
    /// the environment are still live.
    Registered(Environment, u32),
    /// Refused before either finalizer: the watchdog had expired.
    Expired(Environment),
    /// The watchdog expired after finish finalized the timer subsystem; see
    /// [`Contained`].
    Contained(Contained),
}

/// The outcome of a finish that finalized the timer subsystem and then found
/// its watchdog expired. Found before the environment finalizer, the expiry
/// leaves the rest of the native environment initialized; found once that
/// finalizer returned, it leaves the environment finalized. The native state
/// stays as it is for the supervisor's containment and for the rest of the
/// process's life. This value marks that state; its only operation is drop,
/// which runs no finalizer and leaves the native state as it is. It is a
/// distinct type with no methods and no conversion to [`Environment`], so
/// every environment operation rejects it.
///
/// The type system rejects registration, finish and conversion back to an
/// environment:
///
/// ```compile_fail,E0308
/// # use kestrike::native::*;
/// # use kestrike::storage::*;
/// # fn f(contained: Contained, arena: &BufferArena<LinuxPlatform>, policy: DmaPolicy) {
/// let _ = ArenaRegistration::register(&contained, arena, policy);
/// # }
/// ```
///
/// ```compile_fail,E0599
/// # use kestrike::native::*;
/// # fn f(contained: Contained, watchdog: &Watchdog) {
/// let _ = contained.finish(watchdog);
/// # }
/// ```
///
/// ```compile_fail,E0308
/// # use kestrike::native::*;
/// # fn f(contained: Contained) -> Environment {
/// Environment::from(contained)
/// # }
/// ```
///
/// Stable rustdoc checks that each example fails to compile;
/// `cargo +nightly test --doc` also matches each error code against its
/// stated cause.
#[derive(Debug)]
#[must_use = "a contained finish leaves the native state as it is for the supervisor"]
pub struct Contained {
    _owner_thread: PhantomData<*mut ()>,
}

// A contained value's drop runs no code, so it runs no finalizer.
const _: () = assert!(!std::mem::needs_drop::<Contained>());

/// The native finalizers finish runs, in this order.
///
/// WHAT A FINALIZER GIVES BACK is read in the pinned native sources, in the
/// copy the native build makes: SPDK and DPDK at the commits that
/// `crates/spdk-sys/native/install.sh` pins, with the patches of
/// `crates/spdk-sys/native/patches` applied. A line below is of that copy
/// of SPDK's tree, where DPDK stands under `dpdk/`. The timers' finalizer
/// and the environment's detach, reset and stop no function that the
/// init's bus probe enabled, and behind them NO BUFFER WHOSE ADDRESS THE
/// PROBE PROGRAMMED IS FREED OR LOSES ITS MAPPING. An init that returned
/// 0 shows no function enabled: it probes none where it is allowed no
/// device, and the EAL logs a bus's failed probe and goes on
/// (`dpdk/lib/eal/common/eal_common_bus.c` 78 to 91). Where the
/// probe enabled an ENA, its driver gave the card the addresses of up to
/// six buffers, as the driver's own use of each shows its direction:
/// three that the card writes (the register-read response, the admin
/// completion queue and the event queue), two that it reads (the admin
/// submission queue and the host information), and the debug area, which
/// the driver neither reads nor writes behind its allocation. The
/// decision of 2027-01-01 on these finalizers, under `docs/decisions/`,
/// lists each with the place where its address is given. Each is a zone
/// of the EAL's heap (`ena_mem_alloc_coherent`,
/// `dpdk/drivers/net/ena/ena_ethdev.c` 4134 to 4173), which the driver
/// alone frees. So, as far as a function uses no address but those that
/// its driver gave it, the two may run behind a probe with no stop of a
/// function shown, as the initialization runs them where its timers or
/// its core fail. The ring's end has no such leave. Where the
/// initialization installed pins, it is the one of the three that gives
/// up a hold on such a buffer's pages, so it runs only behind a proven
/// stop of every user of the frames that its pins hold. The reading is
/// of sources: no run on a device shows it, and what becomes of that
/// memory at the process's end is no part of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Finalizer {
    /// `rte_timer_subsystem_finalize` (`dpdk/lib/timer/rte_timer.c` 187 to
    /// 203). It frees the timer library's own zone into the EAL's heap at
    /// the zone's last user. No probe was found to give that zone's
    /// address to a function. The heap looks for pages to return to the
    /// system only inside the element that this free leaves free
    /// (`malloc_heap_free`,
    /// `dpdk/lib/eal/common/malloc_heap.c` 857 to 943), and an element in
    /// use, as each buffer a driver reserved is, is no part of it. Of the
    /// whole pages inside that element it passes over those that carry
    /// `RTE_MEMSEG_FLAG_DO_NOT_FREE` from the first on, as far as they
    /// stand in a row (926 to 940), and it returns where none is left
    /// (942 to 943), ahead of its notice of a free and of any unmap. The
    /// EAL sets that flag on the pages it allocates at its start
    /// (`dpdk/lib/eal/common/eal_common_dynmem.c` 322 to 328), and the
    /// pre-init hook `keep_pages` sets it on the pages of each allocation
    /// that the EAL announces. So where every page of the range carries
    /// the flag, the row is the whole range and no page is unmapped: the
    /// zone's bytes stay mapped as they stood, for the process and for a
    /// device.
    Timers,
    /// `spdk_env_fini` (`lib/env_dpdk/init.c` 783 to 787). It calls
    /// `spdk_env_dpdk_post_fini` (`init.c` 597 to 607) and nothing else,
    /// which frees SPDK's translation tables, memory of the process heap
    /// (`vtophys_fini`, `lib/env_dpdk/memory.c` 1617 to 1623, and
    /// `mem_map_fini`, `memory.c` 799 to 804, through `spdk_mem_map_free`,
    /// `memory.c` 298 to 329), drops SPDK's records of removed devices of
    /// its own PCI drivers, attempts to unregister its device event
    /// callback, which frees the matching entry where one stands and is
    /// not running (`pci_env_fini`, `lib/env_dpdk/pci.c` 342 to 359), and
    /// frees the EAL's argument strings. It calls nothing of DPDK's bus or
    /// of a port, and no `rte_eal_cleanup`, which stands in the library's
    /// exit destructor alone (`init.c` 774 to 781). The walk ahead of the
    /// tables' free reads SPDK's own registrations of the EAL's segments
    /// (`memory.c` 780 to 785). For such a region, where the EAL gives
    /// its address a valid IOVA, the walk clears a translation in SPDK's
    /// tables and nothing else (`memory.c` 1319 to 1327). Its one unmap
    /// from an IOMMU (`memory.c` 1270 to 1316) is of a region that the
    /// EAL does not manage and that is no BAR, as an application's own
    /// registration brings, and this finalizer runs with no such
    /// registration standing.
    Environment,
    /// The end of the pin's ring, for an environment whose own
    /// initialization made it. It ends every pin of the ring, and with
    /// them the hold on the frames of the libraries' pages. So it runs
    /// only behind a proven stop of every user of those frames, a
    /// function that the init's probe enabled among them.
    Ring,
}

/// The process's initialization latch. Only [`Native`] lends it, so only
/// [`Environment::initialize`] and a [`Reservation`] write it. An
/// initialization sets it once its configuration checks pass, and it then
/// stays set for the life of the process, so after any finish outcome a
/// later `initialize` with a valid configuration returns
/// `AlreadyInitialized`. A reservation sets it ahead of those checks and
/// clears it only where no initialization spent the reservation.
static INITIALIZED: AtomicBool = AtomicBool::new(false);

/// `LATCHING` keeps a reservation from swapping the latch between `ahead_of`'s clear-latch check and the return of `install`.
static LATCHING: Mutex<()> = Mutex::new(());

/// The one start a latch admits, held ahead of its initialization. While
/// the value lives the latch is set, so no other reservation and no
/// `initialize` passes it. [`Environment::initialize_reserved`] spends the
/// value once its configuration checks pass, and the latch then stays set
/// for the life of the process. Dropped unspent, the value clears the
/// latch: no native step ran under it, so the process's one environment is
/// unspent.
#[derive(Debug)]
pub(crate) struct Reservation<'l> {
    latch: &'l AtomicBool,
}

impl<'l> Reservation<'l> {
    /// Sets `latch` and returns its reservation; `None` where the latch is already set.
    fn take(latch: &'l AtomicBool) -> Option<Self> {
        let _latching = LATCHING.lock().unwrap_or_else(PoisonError::into_inner);
        (!latch.swap(true, Ordering::AcqRel)).then(|| Self { latch })
    }

    /// Leaves the latch set for the life of the process.
    fn spend(self) {
        std::mem::forget(self);
    }

    /// A reservation of a test's own latch.
    #[cfg(test)]
    pub(crate) fn of(latch: &'l AtomicBool) -> Option<Self> {
        Self::take(latch)
    }

    /// Spends the reservation as an initialization past its configuration
    /// checks does, for a test's scripted environment stage.
    #[cfg(test)]
    pub(crate) fn spent(self) {
        self.spend();
    }
}

impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        self.latch.store(false, Ordering::Release);
    }
}

#[cfg(any(test, feature = "measure"))]
fn ahead_of(latch: &AtomicBool, install: impl FnOnce()) -> bool {
    let _latching = LATCHING.lock().unwrap_or_else(PoisonError::into_inner);
    if latch.load(Ordering::Acquire) {
        return false;
    }
    install();
    true
}

/// The native steps of initialization, in the order
/// [`Environment::initialize_with`] calls them, and the finalizers that
/// [`Environment::finish`] also runs. [`Native`] binds the process's SPDK
/// and DPDK calls; a test binds a script, so every branch of the one
/// coordinator runs without native environment state. The coordinator
/// fills the options' defaults itself through `spdk_env_opts_init`, which
/// writes only the structure it receives.
trait EnvSteps {
    /// The latch these steps initialize under. The coordinator reserves it
    /// before the first step, unless the caller hands it a reservation, and
    /// a latch already set refuses the attempt.
    fn latch(&self) -> &AtomicBool;
    /// Runs the pre-init hooks in order and returns the first failure.
    fn pre_init(&mut self) -> Result<(), i32>;
    /// Whether a registration on this host gives a device frames; `None`
    /// where a reading that would decide is missing.
    fn posture(&mut self) -> Option<bool>;
    /// Makes the pin's ring and gives the EAL its page hold, ahead of
    /// [`init`](Self::init) and so of the EAL's first mapped page. `true`
    /// tells that this call made the ring; `false` that a ring stood.
    fn pin(&mut self) -> Result<bool, PinError>;
    /// The first page hold that the pin refused, read behind
    /// [`init`](Self::init): the EAL failed that page's allocation and may
    /// have gone on with another.
    fn unpinned(&mut self) -> Option<PinError>;
    /// Runs SPDK's environment init with `opts` and returns its result
    /// with the native log it wrote.
    ///
    /// # Safety
    ///
    /// Every string and array `opts` points to is valid and outlives the
    /// call, and the reservation that set [`latch`](Self::latch) admitted
    /// this init.
    unsafe fn init(&mut self, opts: &sys::spdk_env_opts) -> (i32, String);
    /// A `true` result means the capture stream is open and [`init`](Self::init) returns the native log in memory.
    fn captures(&mut self) -> bool;
    /// Writes `log`, the native log an init returned, with [`echo`], to the
    /// stream the native libraries log to. Where neither the native log's destination nor the shim's stream stands, the write waits on standard error's reader without bound.
    fn replay(&mut self, log: &str);
    /// Runs DPDK's timer subsystem init and returns its result.
    ///
    /// # Safety
    ///
    /// [`init`](Self::init) returned 0 on this thread.
    unsafe fn init_timers(&mut self) -> i32;
    /// The calling thread's lcore identity.
    fn core(&mut self) -> u32;
    /// Runs one finalizer.
    ///
    /// # Safety
    ///
    /// No DPDK timer is live, and nothing uses a registration or a
    /// translation of the environment behind [`Finalizer::Environment`],
    /// which frees the tables both are read from. A function that the
    /// init's probe enabled is no such user, and across two of the three
    /// alone it may stand enabled, as far as it uses no address but those
    /// that its driver gave it: [`Finalizer::Timers`] and
    /// [`Finalizer::Environment`], behind which no buffer whose address
    /// the probe programmed is freed or loses its mapping, as
    /// [`Finalizer`] states. [`Finalizer::Ring`] has no such leave: it
    /// runs only behind a proven stop of every user of the frames that
    /// the ring's pins hold, a function that the probe enabled among
    /// them, whether or not it leased a registration.
    /// [`Finalizer::Timers`] runs
    /// only after [`init_timers`](Self::init_timers) returned 0 or
    /// `-EALREADY`; [`Finalizer::Environment`] runs only after
    /// [`init`](Self::init) returned 0 and the timers are finalized or
    /// were not initialized; [`Finalizer::Ring`] runs only behind
    /// [`Finalizer::Environment`], for a ring [`pin`](Self::pin) made.
    unsafe fn finalize(&mut self, finalizer: Finalizer);
}

/// The process's SPDK and DPDK calls under the process latch. Only this
/// module names the type, and its two call sites are
/// [`Environment::initialize`] and [`Environment::finish`]; each places
/// every step where its native call's safety requires.
struct Native;

impl EnvSteps for Native {
    fn latch(&self) -> &AtomicBool {
        &INITIALIZED
    }

    fn pre_init(&mut self) -> Result<(), i32> {
        PRE_INIT.iter().try_for_each(|hook| hook())
    }

    fn posture(&mut self) -> Option<bool> {
        super::pin::posture()
    }

    fn pin(&mut self) -> Result<bool, PinError> {
        super::pin::install()
    }

    fn unpinned(&mut self) -> Option<PinError> {
        super::pin::refused()
    }

    unsafe fn init(&mut self, opts: &sys::spdk_env_opts) -> (i32, String) {
        // SAFETY: the caller's contract.
        capture(|| unsafe {
            sys::spdk_sys_log_disable_syslog();
            sys::spdk_env_init(opts)
        })
    }

    fn captures(&mut self) -> bool {
        captured().is_some()
    }

    fn replay(&mut self, log: &str) {
        echo(log);
    }

    unsafe fn init_timers(&mut self) -> i32 {
        // SAFETY: the caller's contract.
        unsafe { sys::rte_timer_subsystem_init() }
    }

    fn core(&mut self) -> u32 {
        // SAFETY: reads this thread's lcore identity.
        unsafe { sys::spdk_sys_rte_lcore_id() }
    }

    unsafe fn finalize(&mut self, finalizer: Finalizer) {
        match finalizer {
            // SAFETY: the caller's contract.
            Finalizer::Timers => unsafe { sys::rte_timer_subsystem_finalize() },
            // SAFETY: the caller's contract.
            Finalizer::Environment => unsafe { sys::spdk_env_fini() },
            Finalizer::Ring => super::pin::end(),
        }
    }
}

/// Maps the timer init result, counting `-EALREADY` as ready: another
/// component of the process initialized the timer subsystem first.
fn timers_ready(rc: i32) -> Result<(), i32> {
    if rc == 0 || rc == -libc::EALREADY {
        Ok(())
    } else {
        Err(rc)
    }
}

/// Extra native arguments: the ENA driver logs its transmit placement policy and LLQ entry size at this level.
const PROBE_LOG_LEVEL: &std::ffi::CStr =
    c"--log-level=pmd.net.ena.driver:info --log-level=bus.pci:info";

pub(crate) fn probe_words(log: &str, bdf: &str) -> String {
    let device = format!("device: {bdf} ");
    let behind = log.lines().skip_while(|line| !line.contains(&device));
    let words = behind
        .skip(1)
        .take_while(|line| !line.contains("Probe PCI driver: "));
    let words: Vec<&str> = words
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    match words.is_empty() {
        true => "it wrote no line".to_owned(),
        false => words.join(" | "),
    }
}

fn last_words(log: &str) -> String {
    let lines: Vec<&str> = log
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    lines[lines.len().saturating_sub(4)..].join(" | ")
}

/// `probed` treats an empty log as inconclusive and returns `true`.
pub(crate) fn probed(log: &str, bdf: &str) -> bool {
    let device = format!("device: {bdf} ");
    let called = |line: &str| line.contains("Probe PCI driver: ") && line.contains(&device);
    log.is_empty() || log.lines().any(called)
}

unsafe extern "C" {
    static mut stderr: *mut libc::FILE;
    fn flockfile(stream: *mut libc::FILE);
    fn funlockfile(stream: *mut libc::FILE);
    fn __fpending(stream: *mut libc::FILE) -> libc::size_t;
}

/// `held_stream` returns the shim's DPDK log stream.
fn held_stream() -> *mut sys::FILE {
    // SAFETY: the call reads the shim's own state under the shim's lock.
    unsafe { sys::spdk_sys_log_stream() }
}

/// The stream a capture restores as DPDK's log stream and an echo writes to: the stream of the native log's destination, once the environment's initialization has set it up, and else the shim's DPDK log stream ([`held_stream`]), which a hold opens and which stays open for the rest of the process. It is null where neither stands.
fn log_stream() -> *mut sys::FILE {
    super::log::stream().unwrap_or_else(held_stream)
}

/// `RestoreLog`'s drop makes the stream [`log_stream`] gives DPDK's log stream again, or standard error where it gives none, unwinding included.
struct RestoreLog;

impl Drop for RestoreLog {
    fn drop(&mut self) {
        // SAFETY: A null stream selects standard error. The destination's stream and the shim's stay open for the rest of the process.
        unsafe { sys::rte_openlog_stream(log_stream()) };
    }
}

/// The process's one memory stream for captured DPDK logs, and the cell
/// holding its buffer and length, both allocated for the process: a thread
/// that read DPDK's log stream before a restore may still write to it,
/// under the stream's lock.
struct Captured {
    stream: *mut libc::FILE,
    cell: *mut (*mut libc::c_char, libc::size_t),
}

// SAFETY: the stream is used only under its own lock, and the cell only by the stream and under that lock.
unsafe impl Send for Captured {}
// SAFETY: as for `Send`.
unsafe impl Sync for Captured {}

/// Opens the capture stream on first use; `None` when `open_memstream` fails.
fn captured() -> Option<&'static Captured> {
    static STREAM: std::sync::OnceLock<Option<Captured>> = std::sync::OnceLock::new();
    STREAM
        .get_or_init(|| {
            let cell = Box::into_raw(Box::new((std::ptr::null_mut(), 0)));
            // SAFETY: the leaked cell outlives the stream, which is never closed.
            let stream = unsafe { libc::open_memstream(&raw mut (*cell).0, &raw mut (*cell).1) };
            (!stream.is_null()).then_some(Captured { stream, cell })
        })
        .as_ref()
}

impl Captured {
    /// Runs `read` with the stream's buffer and length after a flush, all
    /// under the stream's lock, so no writer moves the buffer meanwhile.
    fn flushed<R>(&self, read: impl FnOnce(*mut libc::c_char, libc::size_t) -> R) -> R {
        // SAFETY: the stream is open for the process; holding its lock, the flush updates the cell to the bytes written since the rewind.
        unsafe {
            flockfile(self.stream);
            libc::fflush(self.stream);
            let (buf, len) = *self.cell;
            let whole = libc::ferror(self.stream) == 0;
            let read = read(buf, if whole { len } else { 0 });
            funlockfile(self.stream);
            read
        }
    }
}

/// The capture stream's buffer after a flush under its lock: where the
/// stream's bytes live now. `None` when the stream failed to open.
#[cfg(test)]
pub(crate) fn capture_buffer() -> Option<*const libc::c_char> {
    Some(captured()?.flushed(|buf, _| buf.cast_const()))
}

/// Frees the capture cell while the stream still names it, so the next
/// capture's read of the cell is a use after free that address sanitizer
/// reports.
///
/// # Safety
///
/// Every later use of the capture stream in this process is undefined.
/// Call it only in a child process that ends at the sanitizer's report.
#[cfg(all(test, kestrike_asan))]
pub(crate) unsafe fn release_capture_cell() {
    if let Some(captured) = captured() {
        // SAFETY: the cell came from `Box::into_raw` in `captured`; the caller accepts its dangling uses.
        drop(unsafe { Box::from_raw(captured.cell) });
    }
}

/// Runs `f` with DPDK's log written to memory, and returns its result and
/// the log written meanwhile, by any thread. Once the shim's log callback
/// is installed, an SPDK line outside a hold follows DPDK's stream and
/// lands in the capture as well. Captures run one at a time,
/// each rewinding the one process-wide stream, so its buffer stays as large
/// as the largest capture. When the stream failed to open, `f` runs with
/// DPDK's log unchanged and the returned log is empty.
pub(crate) fn capture<T>(f: impl FnOnce() -> T) -> (T, String) {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let Some(captured) = captured() else {
        return (f(), String::new());
    };
    // One capture at a time owns the stream and DPDK's log.
    let _one = ONE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let stream = captured.stream;
    // SAFETY: the stream is open for the process; the lock orders the rewind before DPDK writes.
    unsafe {
        flockfile(stream);
        libc::rewind(stream);
        funlockfile(stream);
        sys::rte_openlog_stream(stream.cast());
    }
    let restore = RestoreLog;
    let out = f();
    drop(restore);
    let log = captured.flushed(|buf, len| {
        if buf.is_null() {
            String::new()
        } else {
            // SAFETY: the flush left `len` bytes at `buf`, and the stream's lock keeps every writer from moving them during the copy.
            String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(buf.cast::<u8>(), len) })
                .into_owned()
        }
    });
    (out, log)
}

/// `echo` writes each line of `log` to the stream [`log_stream`] gives, under the stream's lock, so other threads using that lock write before or after the whole echo. When `log_stream` gives null, `echo` writes `log` to standard error in parts of at most `PIPE_BUF` bytes, holds the C `stderr` lock across those writes, and ends at the first part that fails; other threads using that lock write before or after the entire sequence. A start sets the native log's destination up ahead of its first capture, or runs under a hold that opened the shim's stream, so only a process that started no environment echoes there.
/// `echo` drops a write's error: a failed write leaves the echo incomplete, and each caller keeps the captured log and acts on the native call's result.
pub(crate) fn echo(log: &str) {
    let stream = log_stream().cast::<libc::FILE>();
    if stream.is_null() {
        use std::io::Write;
        if !super::write_signals_blocked() {
            return;
        }
        let mut error = std::io::stderr().lock();
        // SAFETY: The C library initializes `stderr` before `main`. This thread releases the lock with `funlockfile` after the last write.
        unsafe { flockfile(stderr) };
        for part in log.as_bytes().chunks(libc::PIPE_BUF) {
            if error.write_all(part).is_err() {
                break;
            }
        }
        // SAFETY: This thread holds the `stderr` lock that `flockfile` took above.
        unsafe { funlockfile(stderr) };
        return;
    }
    let lines = log.split_inclusive('\n');
    #[cfg(test)]
    let lines = lines.enumerate().map(|(at, line)| {
        if at != 0 {
            BETWEEN.with_borrow_mut(|between| {
                if let Some(between) = between {
                    between();
                }
            });
        }
        line
    });
    // SAFETY: `stream` is the native log's destination's stream or the shim's DPDK log stream; each is open for byte writes and stays open for the rest of the process.
    unsafe { echoed(stream, lines) };
}

#[cfg(test)]
thread_local! {
    /// When set, the calling thread's `BETWEEN` callback runs under the stream lock before `echoed` writes each line after the first.
    pub(super) static BETWEEN: std::cell::RefCell<Option<Box<dyn FnMut()>>> =
        const { std::cell::RefCell::new(None) };
}

/// `Locked` owns a C stream's lock and releases it on drop, including during an unwind.
pub(super) struct Locked(*mut libc::FILE);

impl Locked {
    /// # Safety
    ///
    /// `stream` is an open C stream and stays open until the guard drops.
    pub(super) unsafe fn new(stream: *mut libc::FILE) -> Self {
        // SAFETY: the caller keeps `stream` open.
        unsafe { flockfile(stream) };
        Self(stream)
    }
}

impl Drop for Locked {
    fn drop(&mut self) {
        // SAFETY: `new` took the lock on this thread, and its caller keeps the stream open until this drop.
        unsafe { funlockfile(self.0) };
    }
}

/// `echoed` writes `lines` to `stream` under the stream's lock. If `lines` unwinds, `echoed` releases the lock.
///
/// # Safety
///
/// `stream` is an open, writable, byte-oriented C stream and stays open through the call.
pub(super) unsafe fn echoed<'a>(stream: *mut libc::FILE, lines: impl Iterator<Item = &'a str>) {
    // SAFETY: The caller keeps the writable, byte-oriented `stream` open through this call, which covers the guard's drop. Each `line` provides `line.len()` readable bytes to `fwrite`. Holding the stream lock through `fflush` prevents other writers using that lock from interleaving output with the echo.
    unsafe {
        let _locked = Locked::new(stream);
        // The added newline separates another writer's unfinished line from the echo's first line: output pending in a stream that buffers, and on the native log's destination, whose stream buffers nothing, the last entry its queue took.
        if __fpending(stream) != 0 || super::log::unfinished(stream) {
            libc::fputc(libc::c_int::from(b'\n'), stream);
        }
        for line in lines {
            libc::fwrite(line.as_ptr().cast(), 1, line.len(), stream);
        }
        libc::fflush(stream);
    }
}

/// While a `Hold` lives, the shim buffers SPDK and DPDK log lines in memory, so native logging proceeds while standard error stalls. Dropping the `Hold` releases the hold, including during unwinding.
struct Hold(());

impl Hold {
    /// # Safety
    ///
    /// During callback installation, the caller must have exclusive access to SPDK's log callback and DPDK's log stream. This constraint covers SPDK and DPDK logging, `spdk_log_open`, `spdk_log_open_ext`, `spdk_log_close`, `rte_openlog_stream`, `rte_log_get_stream`, `rte_eal_init`, and `rte_eal_cleanup`.
    unsafe fn begin() -> Self {
        // SAFETY: The caller has exclusive access to SPDK's log callback and DPDK's log stream while `spdk_sys_log_hold` installs the callback.
        unsafe { sys::spdk_sys_log_hold() };
        Self(())
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        // SAFETY: Each `Hold` comes from `Hold::begin`, and `drop` releases its hold once.
        unsafe { sys::spdk_sys_log_release() };
    }
}

/// `held` appends the buffered lines to `log`, followed by a count line if the buffer refused any lines.
fn held(log: &mut String) {
    let (mut lines, mut part, mut refused) = (Vec::new(), [0u8; 4096], 0u64);
    loop {
        let mut counted = 0;
        // SAFETY: `part` is writable for its length and `counted` for one count.
        let taken = unsafe {
            sys::spdk_sys_log_take(part.as_mut_ptr().cast(), part.len(), &raw mut counted)
        };
        refused = refused.saturating_add(counted);
        lines.extend_from_slice(&part[..taken]);
        // A short take emptied the buffer.
        if taken < part.len() {
            break;
        }
    }
    log.push_str(&String::from_utf8_lossy(&lines));
    if refused > 0 {
        if !lines.is_empty() && !log.ends_with('\n') {
            log.push('\n');
        }
        log.push_str(&format!(
            "kestrike: the held log's buffer refused {refused} lines\n"
        ));
    }
}

/// `Held` delegates to `S`. After `S::init` returns, `Held::init` prepends the buffered lines to its returned log.
struct Held<S>(S);

impl<S: EnvSteps> EnvSteps for Held<S> {
    fn latch(&self) -> &AtomicBool {
        self.0.latch()
    }

    fn pre_init(&mut self) -> Result<(), i32> {
        self.0.pre_init()
    }

    fn posture(&mut self) -> Option<bool> {
        self.0.posture()
    }

    fn pin(&mut self) -> Result<bool, PinError> {
        self.0.pin()
    }

    fn unpinned(&mut self) -> Option<PinError> {
        self.0.unpinned()
    }

    unsafe fn init(&mut self, opts: &sys::spdk_env_opts) -> (i32, String) {
        // SAFETY: `Held::init`'s caller meets the contract of `S::init`.
        let (rc, captured) = unsafe { self.0.init(opts) };
        let mut log = String::new();
        held(&mut log);
        log.push_str(&captured);
        (rc, log)
    }

    fn captures(&mut self) -> bool {
        self.0.captures()
    }

    fn replay(&mut self, log: &str) {
        self.0.replay(log);
    }

    unsafe fn init_timers(&mut self) -> i32 {
        // SAFETY: `Held::init_timers`'s caller meets the contract of `S::init_timers`.
        unsafe { self.0.init_timers() }
    }

    fn core(&mut self) -> u32 {
        self.0.core()
    }

    unsafe fn finalize(&mut self, finalizer: Finalizer) {
        // SAFETY: `Held::finalize`'s caller meets the contract of `S::finalize`.
        unsafe { self.0.finalize(finalizer) }
    }
}

/// The initialized environment, owned by the thread that initialized it.
#[derive(Debug)]
pub struct Environment {
    registrations: Registrations,
    probe_log: String,
    /// Whether this environment's initialization made the pin's ring, which
    /// its finish then ends.
    ring: bool,
    /// The page hold the pin refused inside an initialization that returned
    /// 0. Such an environment is live with its timers not initialized.
    unheld: Option<PinError>,
    _owner_thread: PhantomData<*mut ()>,
}

/// The part of an [`Environment`] that threads share. A registration and
/// its undo proof borrow it on any thread, and the borrow keeps the
/// environment from finishing. Its mutex holds the count of registrations
/// whose native state may still exist, and serializes the native calls that
/// write or read the libraries' table of external memory. SPDK's
/// registration relies on this mutex to serialize its read of DPDK's table
/// with writes to that table.
///
/// Construction of `Registrations` is private to its module:
///
/// ```compile_fail,E0599
/// let _ = kestrike::native::Registrations::default();
/// ```
#[derive(Debug)]
pub struct Registrations(Mutex<u32>, OnceLock<&'static str>);

impl Registrations {
    fn new() -> Self {
        Self(Mutex::new(0), OnceLock::new())
    }

    /// Locks the table of external memory and the count. A panic under the
    /// lock leaves the count valid, so `table` recovers the guard after
    /// poisoning.
    pub(crate) fn table(&self) -> Table<'_> {
        Table(self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    fn get(&self) -> u32 {
        *self.table().0
    }

    /// The environment retains the first lost port's `bdf` for its lifetime.
    pub(crate) fn lose(&self, bdf: &str) {
        let _ = self.1.get_or_init(|| Box::leak(bdf.into()));
    }

    /// An unproven stop at the returned PCI address blocks subsequent port starts throughout the environment.
    pub fn lost_port(&self) -> Option<&'static str> {
        self.1.get().copied()
    }

    /// `lcore` registers the calling thread with the environment and returns the guard of the thread's lcore.
    ///
    /// # Errors
    ///
    /// `lcore` returns `EEXIST` before calling `rte_thread_register` if the calling thread already holds an
    /// lcore. If `rte_thread_register` fails, `lcore` returns `rte_errno`.
    pub fn lcore(&self) -> Result<Lcore<'_>, i32> {
        // SAFETY: reads this thread's lcore identity.
        if unsafe { sys::spdk_sys_rte_lcore_id() } < sys::RTE_MAX_LCORE {
            return Err(libc::EEXIST);
        }
        // SAFETY: The borrow of `Registrations` keeps the environment alive during `rte_thread_register`.
        // The calling thread holds `LCORE_ID_ANY`.
        if unsafe { sys::rte_thread_register() } != 0 {
            // SAFETY: reads this thread's `rte_errno`.
            return Err(unsafe { sys::spdk_sys_rte_errno() });
        }
        Ok(Lcore(PhantomData, PhantomData))
    }

    #[cfg(test)]
    pub(crate) fn locked(&self) -> bool {
        matches!(self.0.try_lock(), Err(std::sync::TryLockError::WouldBlock))
    }
}

/// The lcore of a thread that [`Registrations::lcore`] registered. The thread keeps the lcore until it calls
/// [`release`](Self::release).
#[derive(Debug)]
pub struct Lcore<'e>(PhantomData<&'e Registrations>, PhantomData<*mut ()>);

impl Lcore<'_> {
    /// # Safety
    ///
    /// The driver's stop of each port this thread started has returned, and the thread polls and services
    /// each port only ahead of this call.
    pub unsafe fn release(self) {
        // SAFETY: The caller has finished polling and servicing the ports, and the driver has finished
        // stopping each port the thread started. The `!Send` guard keeps unregistration on the registered
        // thread.
        unsafe { sys::rte_thread_unregister() }
    }
}

pub(crate) struct Table<'r>(MutexGuard<'r, u32>);

impl Table<'_> {
    /// Counts a registration that must end before [`Environment::finish`].
    ///
    /// # Panics
    ///
    /// `registered` panics if the count already equals `u32::MAX`.
    pub(crate) fn registered(&mut self) {
        let count = self.0.checked_add(1);
        *self.0 = count
            .unwrap_or_else(|| unreachable!("registrations are bounded by the process's arenas"));
    }

    /// Retires one registration whose undo succeeded.
    pub(crate) fn unregistered(&mut self) {
        *self.0 = self.0.saturating_sub(1);
    }
}

impl Environment {
    /// Reserves the process's one start ahead of its initialization:
    /// `None` where the process's latch is set, by an earlier
    /// initialization or by a reservation that lives.
    pub(crate) fn reserve() -> Option<Reservation<'static>> {
        Reservation::take(&INITIALIZED)
    }

    #[cfg(any(test, feature = "measure"))]
    pub(crate) fn latched() -> bool {
        INITIALIZED.load(Ordering::Acquire)
    }

    #[cfg(any(test, feature = "measure"))]
    pub(crate) fn ahead(install: impl FnOnce()) -> bool {
        ahead_of(&INITIALIZED, install)
    }

    /// Initializes the process's environment on the calling thread. A
    /// refusal returns once the native log's destination has written the
    /// lines the attempt produced, or behind that destination's one
    /// bounded wait where the error stream does not drain: the calling
    /// thread polls no port there.
    ///
    /// # Errors
    ///
    /// [`EnvError`] naming the step that refused or failed:
    ///
    /// - `Config`, `Directory` and `AlreadyInitialized` return before any native step.
    /// - `PreInit` returns before SPDK's environment init.
    /// - `Pin` returns before SPDK's environment init, and at
    ///   [`PinStep::Posture`] before the latch is set. At
    ///   [`PinStep::Page`] it returns behind that init with no finalizer
    ///   run: where the init had returned 0 the environment stays live for
    ///   the life of the process, since this caller proves no device
    ///   stopped.
    /// - `Timers` returns after the environment is finalized.
    /// - `Core` returns after the timers and then the environment are
    ///   finalized.
    pub fn initialize(config: &EnvConfig<'_>) -> Result<Self, EnvError> {
        Self::initialize_with(config, &mut Native, None, None)
            .inspect_err(|_| super::log::written())
    }

    /// [`initialize`](Self::initialize) under the reservation in
    /// `reservation`, which the caller took from
    /// [`reserve`](Self::reserve) ahead of what it acquired before this
    /// call. The call takes the reservation out of its slot and spends it
    /// once the configuration checks pass. `kept`, where the caller gives
    /// one, gets the init's native log in place of its echo, whatever the
    /// init returned: such a caller writes that log itself, where its own
    /// rule for its lines puts it.
    ///
    /// # Errors
    ///
    /// As for [`initialize`](Self::initialize), without
    /// `AlreadyInitialized` where the slot holds a reservation: the
    /// reservation admits this call. `Config` leaves the reservation in its
    /// slot, so the latch stays set until the caller drops it.
    pub(crate) fn initialize_reserved(
        config: &EnvConfig<'_>,
        files: Option<&HeldStart>,
        reservation: &mut Option<Reservation<'static>>,
        kept: Option<&mut String>,
    ) -> Result<Self, EnvError> {
        Self::initialize_files(config, files, &mut Native, Some(reservation), kept)
            .and_then(Self::ready)
            .inspect_err(|_| super::log::written())
    }

    /// `initialize_held` reserves the process latch and holds native logs through initialization with [`Native`]. `kept` receives, in order, the lines buffered at `Native::init` return, the log returned by `Native::init`, and the lines buffered during the remainder of initialization.
    ///
    /// # Errors
    ///
    /// As for [`initialize`](Self::initialize), and [`EnvError::Capture`].
    pub(crate) fn initialize_held(
        config: &EnvConfig<'_>,
        files: Option<&HeldStart>,
        kept: &mut String,
    ) -> Result<Self, EnvError> {
        let reservation = Self::reserve().ok_or(EnvError::AlreadyInitialized)?;
        // SAFETY: `reservation` sets the process's latch, so `initialize` and `reserve` refuse every other start while the hold installs the callback.
        unsafe { Self::held_with(config, files, Native, reservation, kept) }
    }

    /// The caller supplies the native steps and their latch reservation for [`initialize_held`](Self::initialize_held).
    ///
    /// # Safety
    ///
    /// The caller must meet the contract of [`Hold::begin`].
    unsafe fn held_with(
        config: &EnvConfig<'_>,
        files: Option<&HeldStart>,
        steps: impl EnvSteps,
        reservation: Reservation<'_>,
        kept: &mut String,
    ) -> Result<Self, EnvError> {
        // SAFETY: The caller maintains `Hold::begin`'s installation preconditions until the hold begins.
        let hold = unsafe { Hold::begin() };
        let mut reserved = Some(reservation);
        let (steps, reserved) = (&mut Held(steps), Some(&mut reserved));
        let initialized = Self::initialize_files(config, files, steps, reserved, Some(kept))
            .and_then(Self::ready);
        drop(hold);
        held(kept);
        initialized
    }

    /// [`initialize`](Self::initialize) with the native steps supplied,
    /// including the latch they lend. It validates `config` first, so a
    /// refused configuration leaves `steps.latch()` clear and calls no step.
    /// It then takes the reservation out of `reserved`, the caller's slot
    /// for its reservation of that latch, and spends it, or reserves the
    /// latch itself where the caller holds none, and a latch already set
    /// refuses with `AlreadyInitialized` before any step. A refused
    /// configuration leaves the caller's reservation in its slot.
    /// The posture is read ahead of the latch. The steps then run in
    /// order: pre-init, the pin's ring on a posture that gives frames,
    /// environment init, timer init, core identity. A page hold the pin
    /// refused is read at the environment init's return and ends the
    /// attempt there by its name. A timer failure finalizes the
    /// environment, and a wrong core finalizes the timers and then the
    /// environment. Behind the
    /// environment init, whatever it returned, its native log is echoed to
    /// the stream the native libraries log to, or appended to `kept` where
    /// the caller gives one, with no echo.
    fn initialize_with(
        config: &EnvConfig<'_>,
        steps: &mut impl EnvSteps,
        reserved: Option<&mut Option<Reservation<'_>>>,
        kept: Option<&mut String>,
    ) -> Result<Self, EnvError> {
        Self::initialize_files(config, None, steps, reserved, kept).and_then(Self::ready)
    }

    fn ready(self) -> Result<Self, EnvError> {
        // A caller of this road has no stop to prove ahead of a finalizer. An environment that a refused hold left unready stays live for the life of the process, with its ring and its pins, and the refusal counts as probed.
        match self.unheld {
            Some(refused) => Err(EnvError::Pin(refused)),
            None => Ok(self),
        }
    }

    pub(crate) fn initialize_placed(
        config: &EnvConfig<'_>,
        held: Option<&HeldStart>,
        reservation: &mut Option<Reservation<'static>>,
        kept: Option<&mut String>,
    ) -> Result<Self, EnvError> {
        Self::initialize_files(config, held, &mut Native, Some(reservation), kept)
            .inspect_err(|_| super::log::written())
    }

    /// `initialize_files` passes the directory from [`placed`] to the native steps. If `placed` returns an error, `initialize_files` propagates it before setting the latch or calling the first native step.
    fn initialize_files(
        config: &EnvConfig<'_>,
        held: Option<&HeldStart>,
        steps: &mut impl EnvSteps,
        reserved: Option<&mut Option<Reservation<'_>>>,
        kept: Option<&mut String>,
    ) -> Result<Self, EnvError> {
        let (placed, files) = placed(config, held)?;
        let dir = hugedir(&placed).ok_or(EnvError::Config)?;
        if config.core >= sys::RTE_MAX_LCORE {
            return Err(EnvError::Config);
        }
        let core_mask = CString::new(format!("[{}]", config.core)).map_err(|_| EnvError::Config)?;
        let main_core = i32::try_from(config.core).map_err(|_| EnvError::Config)?;
        if kept.is_some() && !steps.captures() {
            return Err(EnvError::Capture);
        }
        // THE POSTURE IS READ AHEAD OF THE LATCH: a posture that cannot be read refuses here, with the caller's reservation left in its slot and the latch as it was, so the process can start again once the host reads. An environment that is allowed no device gives no device a frame, so an unread posture pins nothing for it.
        let frames = match steps.posture() {
            Some(frames) => frames,
            None if config.allowed.is_empty() => false,
            None => {
                let step = PinStep::Posture;
                return Err(EnvError::Pin(PinError { step, code: 0 }));
            }
        };
        let reservation = match reserved.and_then(Option::take) {
            Some(reservation) => {
                // The unsafe init below rests on the reservation being of the latch these steps initialize under.
                assert!(
                    std::ptr::eq(reservation.latch, steps.latch()),
                    "the reservation is of the steps' latch"
                );
                reservation
            }
            None => Reservation::take(steps.latch()).ok_or(EnvError::AlreadyInitialized)?,
        };
        reservation.spend();
        steps.pre_init().map_err(EnvError::PreInit)?;
        let ring = frames && steps.pin().map_err(EnvError::Pin)?;
        let mut allowed: Vec<sys::spdk_pci_addr> = config
            .allowed
            .iter()
            .map(|a| sys::spdk_pci_addr {
                domain: a.domain,
                bus: a.bus,
                dev: a.device,
                func: a.function,
            })
            .collect();
        let mut opts = sys::spdk_env_opts {
            opts_size: size_of::<sys::spdk_env_opts>(),
            ..Default::default()
        };
        // SAFETY: `opts` is a sized options structure.
        unsafe { sys::spdk_env_opts_init(&mut opts) };
        opts.name = c"kestrike".as_ptr();
        opts.core_mask = core_mask.as_ptr();
        opts.main_core = main_core;
        opts.shm_id = -1;
        opts.hugepage_single_segments = files == Files::Named;
        opts.hugedir = dir.as_ptr();
        opts.env_context = PROBE_LOG_LEVEL.as_ptr().cast_mut().cast();
        opts.no_pci = allowed.is_empty();
        opts.num_pci_addr = allowed.len();
        opts.pci_allowed = if allowed.is_empty() {
            std::ptr::null_mut()
        } else {
            allowed.as_mut_ptr()
        };
        // SAFETY: `dir`, `core_mask`, `allowed` and the two constants
        // `opts` points to live to the end of this function, and the
        // reservation spent above set the steps' latch.
        let (rc, probe_log) = unsafe { steps.init(&opts) };
        match kept {
            Some(kept) => kept.push_str(&probe_log),
            None => steps.replay(&probe_log),
        }
        // THE FIRST REFUSED HOLD IS TAKEN AT THE LIBRARY'S RETURN: it names the failure ahead of every later step, so no timer's or core's refusal stands in its place.
        let unheld = steps.unpinned();
        if rc != 0 {
            let called = |a: &PciAddress| {
                let PciAddress {
                    domain,
                    bus,
                    device,
                    function,
                } = a;
                probed(
                    &probe_log,
                    &format!("{domain:04x}:{bus:02x}:{device:02x}.{function:x}"),
                )
            };
            return Err(match unheld {
                Some(refused) => EnvError::Pin(refused),
                None if config.allowed.is_empty() || config.allowed.iter().any(called) => {
                    EnvError::Init(rc)
                }
                None => EnvError::Unprobed {
                    code: rc,
                    words: last_words(&probe_log),
                },
            });
        }
        if unheld.is_some() {
            // The init returned 0, so its probe ran and a device may write the library's pages. No finalizer runs here: the environment goes back live, with its timers not initialized, to a caller that proves its devices stopped ahead of the finish.
            return Ok(Self {
                registrations: Registrations::new(),
                probe_log,
                ring,
                unheld,
                _owner_thread: PhantomData,
            });
        }
        // NO BUFFER WHOSE ADDRESS THE PROBE PROGRAMMED IS FREED OR LOSES ITS MAPPING ON THE TWO WAYS OUT BELOW. The init returned 0, so its probe ran where it was allowed a device. Where that probe enabled a function, its driver gave the card the addresses of some or all of the buffers that [`Finalizer`] names, in the library's hugepage memory, and no stop of it is shown here. Read in the pinned native sources, the environment's finalizer (`spdk_env_fini`, `lib/env_dpdk/init.c` 783 to 787) frees SPDK's own tables of the process heap, and the timers' (`rte_timer_subsystem_finalize`, `dpdk/lib/timer/rte_timer.c` 187 to 203), which the way out of the other core alone runs, frees the timer library's own zone into the EAL's heap. Neither detaches, resets or stops a function, and neither frees or unmaps such a buffer; [`Finalizer`] gives each place. Neither way out ends the ring, so where the initialization installed pins, they still hold those buffers' frames. Such a function stands as the probe left it, and the refusal counts as probed, which tells its holder so.
        // SAFETY: `init` returned 0 on this thread; nothing has used the
        // environment yet, so no timer is live and nothing uses a
        // registration or a translation of it when a timer failure
        // finalizes it. A function the probe enabled may be live: behind
        // the finalizer no buffer whose address the probe programmed is
        // freed or loses its mapping.
        if let Err(rc) = timers_ready(unsafe { steps.init_timers() }) {
            unsafe { steps.finalize(Finalizer::Environment) };
            return Err(EnvError::Timers(rc));
        }
        let found = steps.core();
        if found != config.core {
            // SAFETY: the timer init returned 0 or -EALREADY and nothing
            // has used the environment yet, so no timer is live and
            // nothing uses a registration or a translation of it; the
            // environment finalizes after the timers. A function the
            // probe enabled may be live: behind the two finalizers no
            // buffer whose address the probe programmed is freed or
            // loses its mapping.
            unsafe {
                steps.finalize(Finalizer::Timers);
                steps.finalize(Finalizer::Environment);
            }
            return Err(EnvError::Core {
                expected: config.core,
                found,
            });
        }
        Ok(Self {
            registrations: Registrations::new(),
            probe_log,
            ring,
            unheld: None,
            _owner_thread: PhantomData,
        })
    }

    /// The page hold the pin refused inside this environment's
    /// initialization, which returned 0: the environment is live and not
    /// ready, with its timers not initialized. Its holder makes no
    /// registration through it, proves the devices it was allowed stopped
    /// and then finishes it. `None` for a ready environment.
    pub(crate) fn unheld(&self) -> Option<PinError> {
        self.unheld
    }

    /// The native log initialization wrote, including each probed driver's report.
    pub fn probe_log(&self) -> &str {
        &self.probe_log
    }

    /// The part of the environment that a registration borrows.
    pub fn registrations(&self) -> &Registrations {
        &self.registrations
    }

    /// An environment for unit tests of registration bookkeeping; it makes no native call.
    #[cfg(test)]
    pub(crate) fn detached() -> Self {
        Self {
            registrations: Registrations::new(),
            probe_log: String::new(),
            ring: false,
            unheld: None,
            _owner_thread: PhantomData,
        }
    }

    /// A [`detached`](Self::detached) environment that the refused hold `unheld` left unready.
    #[cfg(test)]
    pub(crate) fn unready(unheld: PinError) -> Self {
        Self {
            unheld: Some(unheld),
            ..Self::detached()
        }
    }

    /// Simulates a successful registration for bookkeeping tests.
    #[cfg(test)]
    pub(crate) fn registered(&self) {
        self.registrations.table().registered();
    }

    /// Finalizes the timer subsystem and then the environment, each only
    /// while `watchdog` has not expired. A finish that ran both finalizers
    /// inside the watchdog's deadline then waits, behind the watchdog's
    /// disarm, for the native log's destination to write the lines it
    /// holds, at most that destination's one bounded wait: the port is
    /// closed ahead of a finish, so the calling thread polls none. The
    /// process stays latched as initialized after every outcome, so a later
    /// [`initialize`](Self::initialize) with a valid configuration returns
    /// `AlreadyInitialized`.
    ///
    /// THE STOP OF EVERY USER OF THE RING'S FRAMES IS THE CALLER'S TO PROVE:
    /// this call reads the count of live registrations and nothing of a
    /// device. Where this environment made its ring, the caller proves,
    /// ahead of this call, that every function and every controller that
    /// could use a frame held by the ring's pins is stopped now, by a stop
    /// that came behind the last enable of each. The end of a lease does
    /// not show it: a range lease ends by the proof of a drained tenure,
    /// and a port's function can be enabled again behind an earlier proof.
    /// A function the environment was allowed that leased none,
    /// as each allowed function of a caller that registered nothing, can
    /// stand enabled by the initialization's probe. The timers' finalizer
    /// and the environment's stop no such function, and behind them no
    /// buffer whose address the probe programmed is freed or loses its
    /// mapping, as this module's `Finalizer` states from the pinned
    /// native sources. The end of a ring this environment made ends the
    /// pins that hold the frames of the libraries' pages. For its network
    /// port the bring-up's own stop serves, at
    /// [`ReleaseStage::PortStop`](super::bringup::ReleaseStage::PortStop):
    /// where a port of the environment holds the function, it resets the
    /// function and reads the reset back. The
    /// acceptance mode of `kestrike-soak` states at its step
    /// (`soak::acceptance::opened`) why its one allowed function stands
    /// unopened wherever it finishes with nothing registered.
    ///
    /// # Errors
    ///
    /// - [`Unfinished::Registered`] while a registration made through the
    ///   environment is live; no finalizer ran.
    /// - [`Unfinished::Expired`] when the watchdog expired before the timer
    ///   finalizer; no finalizer ran.
    /// - [`Unfinished::Contained`] when the watchdog expired after the timer
    ///   finalizer: found before the environment finalizer, only the timer
    ///   finalizer ran; found once the environment finalizer returned, both
    ///   ran, and a ring this environment made stands with its pins.
    pub fn finish(self, watchdog: &Watchdog) -> Result<(), Unfinished> {
        self.finish_with(
            watchdog,
            // SAFETY: `finish_with` runs a finalizer only after it saw zero
            // live registrations, and every device stops before its
            // registration ends and detaches only against the undo's proof,
            // which borrows the environment this call consumes, so no DPDK
            // timer is live and nothing uses a registration or a
            // translation of the environment. `Timers` and `Environment`
            // ask no more: a function that the probe enabled may stand
            // enabled across those two. `finish_with` asks for `Timers`
            // before `Environment`, and `initialize` returns an
            // environment only after both inits returned ready.
            // `Ring` asks for a proven stop of every user of the frames
            // that its pins hold. That proof is the caller's duty, as
            // this function's document states under THE STOP OF EVERY
            // USER OF THE RING'S FRAMES IS THE CALLER'S TO PROVE; no
            // type of this crate holds the caller to it.
            // `finish_with` asks for `Ring` behind `Environment`, for a
            // ring that this environment's initialization made.
            |finalizer| unsafe { Native.finalize(finalizer) },
        )
    }

    pub(crate) fn finish_with(
        self,
        watchdog: &Watchdog,
        mut finalize: impl FnMut(Finalizer),
    ) -> Result<(), Unfinished> {
        let live = self.registrations.get();
        if live > 0 {
            return Err(Unfinished::Registered(self, live));
        }
        if watchdog.due() {
            return Err(Unfinished::Expired(self));
        }
        // An environment that a refused hold left unready never initialized its timers.
        if self.unheld.is_none() {
            finalize(Finalizer::Timers);
        }
        if watchdog.due() {
            return Err(Unfinished::Contained(Contained {
                _owner_thread: PhantomData,
            }));
        }
        finalize(Finalizer::Environment);
        // WHO LAID THE RING ENDS IT: the ring this environment's initialization made ends here, behind the environment's finalizer, which the caller reached behind its devices' proven stop. A ring that stood at that initialization is its maker's to end. The deadline is asked ahead of the ring as ahead of the environment: behind an expiry the supervisor was asked to contain, and the pins stand with the pages they hold.
        if self.ring {
            if watchdog.due() {
                return Err(Unfinished::Contained(Contained {
                    _owner_thread: PhantomData,
                }));
            }
            finalize(Finalizer::Ring);
        }
        // `Ok` lets the caller go on to its later teardown steps, which an
        // expiry skips, so a finish whose deadline had passed by the time
        // the environment finalizer returned ends contained: the disarm
        // reads the watchdog's clock, and a deadline it finds passed is
        // expired whether or not the worker has run.
        match watchdog.disarm() {
            Disarm::Ended => {
                super::log::written();
                Ok(())
            }
            Disarm::Expired => Err(Unfinished::Contained(Contained {
                _owner_thread: PhantomData,
            })),
        }
    }
}

#[cfg(test)]
#[path = "env_init_tests.rs"]
pub(crate) mod init_tests;

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::native::registration_tests::Recorder;
    use crate::native::watchdog_tests::scripted;

    #[test]
    fn timers_initialized_by_another_driver_count_as_ready() {
        assert_eq!(timers_ready(0), Ok(()));
        assert_eq!(timers_ready(-libc::EALREADY), Ok(()));
        assert_eq!(timers_ready(-libc::ENOMEM), Err(-libc::ENOMEM));
    }

    #[derive(Debug, Clone, Copy)]
    enum Expiry {
        Never,
        BeforeFinish,
        During(Finalizer),
    }

    /// Setting expiry inside the finalizer callback lets the tests verify
    /// that each watchdog check runs after the finalizer it follows.
    fn finish(env: Environment, expiry: Expiry) -> (Result<(), Unfinished>, Vec<Finalizer>) {
        let supervisor = Arc::new(Recorder::new());
        let (watchdog, deadline) = scripted(supervisor);
        if matches!(expiry, Expiry::BeforeFinish) {
            assert!(deadline.pass(), "the deadline passed before the finish");
        }
        let mut calls = Vec::new();
        let outcome = env.finish_with(&watchdog, |finalizer| {
            calls.push(finalizer);
            if matches!(expiry, Expiry::During(during) if during == finalizer) {
                assert!(deadline.pass(), "the deadline passed in {finalizer:?}");
            }
        });
        (outcome, calls)
    }

    /// A live registration refuses before either finalizer, ahead of an
    /// expired watchdog too: the environment comes back with its count kept.
    #[test]
    fn a_live_registration_refuses_before_either_finalizer() {
        for (expiry, live) in [
            (Expiry::Never, 1),
            (Expiry::BeforeFinish, 1),
            (Expiry::Never, 2),
            (Expiry::BeforeFinish, 2),
        ] {
            let env = Environment::detached();
            for _ in 0..live {
                env.registered();
            }
            let (outcome, calls) = finish(env, expiry);
            let Err(Unfinished::Registered(env, count)) = outcome else {
                panic!("refused live: {outcome:?}");
            };
            assert_eq!(count, live, "{expiry:?}");
            assert!(calls.is_empty(), "no finalizer ran");
            assert_eq!(env.registrations.get(), live, "the count is kept");
            let (again, calls) = finish(env, expiry);
            assert!(
                matches!(again, Err(Unfinished::Registered(_, count)) if count == live),
                "{expiry:?}: a second finish refuses with the same count: {again:?}"
            );
            assert!(calls.is_empty(), "no finalizer ran");
        }
    }

    #[test]
    fn a_finish_under_a_running_watchdog_finalizes_timers_then_the_environment() {
        let (outcome, calls) = finish(Environment::detached(), Expiry::Never);
        assert!(outcome.is_ok(), "{outcome:?}");
        assert_eq!(calls, [Finalizer::Timers, Finalizer::Environment]);
    }

    /// A watchdog expired before the first finalizer returns the live
    /// environment, which a later finish under a running watchdog completes:
    /// timers, then the environment, each once.
    #[test]
    fn an_expiry_before_the_finalizers_returns_the_live_environment() {
        let (outcome, calls) = finish(Environment::detached(), Expiry::BeforeFinish);
        let Err(Unfinished::Expired(env)) = outcome else {
            panic!("refused live: {outcome:?}");
        };
        assert!(calls.is_empty(), "no finalizer ran");
        let (outcome, calls) = finish(env, Expiry::Never);
        assert!(outcome.is_ok());
        assert_eq!(calls, [Finalizer::Timers, Finalizer::Environment]);
    }

    /// A watchdog that expires once the timers are finalized ends the
    /// finish contained, with `Timers` the only finalizer run.
    #[test]
    fn an_expiry_after_the_timers_ends_contained() {
        let (outcome, calls) = finish(Environment::detached(), Expiry::During(Finalizer::Timers));
        let Err(Unfinished::Contained(_)) = outcome else {
            panic!("contained: {outcome:?}");
        };
        assert_eq!(calls, [Finalizer::Timers]);
    }

    /// A watchdog that expires while the environment finalizer runs has
    /// expired after the timers were finalized, so the finish ends contained,
    /// with both finalizers run. A ring the environment's initialization made
    /// then stands: the finish asks the deadline ahead of the ring's end, so
    /// no pin is given back behind the word that the supervisor was asked to
    /// contain. The same environment under a deadline with time left ends its
    /// ring behind the environment's finalizer.
    ///
    /// The case rejects a finish that ends the ring behind the environment's
    /// finalizer whatever the deadline reads.
    #[test]
    fn an_expiry_inside_the_environment_finalizer_ends_contained() {
        let made = || Environment {
            ring: true,
            ..Environment::detached()
        };
        let down = [Finalizer::Timers, Finalizer::Environment];
        for env in [Environment::detached(), made()] {
            let (outcome, calls) = finish(env, Expiry::During(Finalizer::Environment));
            assert_eq!(calls, down);
            assert!(
                matches!(outcome, Err(Unfinished::Contained(_))),
                "a watchdog expired after the timer finalizer leaves only Contained: {outcome:?}"
            );
        }
        let (outcome, calls) = finish(made(), Expiry::Never);
        assert!(outcome.is_ok(), "{outcome:?}");
        assert_eq!(calls, [down[0], down[1], Finalizer::Ring]);
    }

    #[test]
    fn a_deadline_crossed_ahead_of_a_finalizer_stops_the_finish_before_that_finalizer() {
        let supervisor = Arc::new(Recorder::new());
        let (watchdog, deadline) = scripted(supervisor.clone());
        deadline.cross();
        assert!(!watchdog.expired(), "the worker published no expiry");
        let outcome = Environment::detached().finish_with(&watchdog, |finalizer| {
            panic!("{finalizer:?} ran at the deadline")
        });
        assert!(
            matches!(outcome, Err(Unfinished::Expired(_))),
            "{outcome:?}"
        );
        drop(watchdog);
        assert_eq!(supervisor.requests(), 1);

        let supervisor = Arc::new(Recorder::new());
        let (watchdog, deadline) = scripted(supervisor.clone());
        let mut calls = Vec::new();
        let outcome = Environment::detached().finish_with(&watchdog, |finalizer| {
            calls.push(finalizer);
            deadline.cross();
            assert!(!watchdog.expired(), "the worker published no expiry");
        });
        assert_eq!(calls, [Finalizer::Timers]);
        assert!(
            matches!(outcome, Err(Unfinished::Contained(_))),
            "{outcome:?}"
        );
        drop(watchdog);
        assert_eq!(supervisor.requests(), 1);
    }

    /// The clock reaches the deadline inside the environment finalizer while
    /// the worker stays in its wait, so no expiry is published when the
    /// finalizer returns. The finish's final checkpoint reads the clock under
    /// the watchdog's lock: the finish ends contained, and the worker asks
    /// the supervisor to contain once.
    #[test]
    fn a_finalizer_that_crosses_the_deadline_ahead_of_the_disarm_ends_contained() {
        let supervisor = Arc::new(Recorder::new());
        let (watchdog, deadline) = scripted(supervisor.clone());
        let mut calls = Vec::new();
        let outcome = Environment::detached().finish_with(&watchdog, |finalizer| {
            calls.push(finalizer);
            if finalizer == Finalizer::Environment {
                deadline.cross();
                assert!(!watchdog.expired(), "the worker published no expiry");
            }
        });
        assert_eq!(calls, [Finalizer::Timers, Finalizer::Environment]);
        assert!(
            matches!(outcome, Err(Unfinished::Contained(_))),
            "a deadline crossed ahead of the last check leaves only Contained: {outcome:?}"
        );
        assert!(watchdog.expired(), "the checkpoint published the expiry");
        drop(watchdog);
        assert_eq!(
            supervisor.requests(),
            1,
            "the worker contained the latched expiry"
        );
    }
}
