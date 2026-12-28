//! Owner and client over the ENA poll-mode driver on the approved host pair,
//! each on its dataplane ENI bound by `kestrike-bind`: multi-frame GETs
//! with held leases, low-latency placement, allowance counters, the proven
//! port stop and the teardown order, and in-place recovery.
//!
//! The hardware tests are ignored by default and require
//! `KESTRIKE_MAPPINGS` to name the mappings file. A case whose stage
//! brings no device starts over its host's record with the controller
//! left out, whatever that record holds.
//! Each host has hugepages reserved, its ENI bound with the approved
//! write-combining modules, and runs as root, alone. The owner host serves
//! for `KESTRIKE_SERVE_SECONDS` (300 by default) while the client host
//! fetches; `KESTRIKE_PEER` names the other host's ENI address:
//!
//! ```text
//! sudo KESTRIKE_MAPPINGS=/run/kestrike/mappings KESTRIKE_PEER=10.0.1.9 \
//!     target/debug/deps/kestrike-<hash> --ignored net::ena_hardware_tests::the_owner_serves --nocapture
//! sudo KESTRIKE_MAPPINGS=/run/kestrike/mappings KESTRIKE_PEER=10.0.1.5 \
//!     target/debug/deps/kestrike-<hash> --ignored net::ena_hardware_tests::the_client_fetches --nocapture
//! ```
//!
//! The single-host tests prove the port's stop and the teardown order: one
//! from an idle port, one with accepted source-backed PUT DATA and the
//! receive ring posted at the stop, which records the stop certificate and
//! the custody it ends. Three more single-host tests fail a start on the
//! device and require what the failed start leaves, and each test process
//! must then exit with status 0. A start whose view
//! refuses ends with its typed error and a complete release, which stops
//! the port and closes it ahead of the case's pass line. A start whose
//! port's attach refuses ends with its typed error and a complete release
//! that holds no port's close: no port attached, so the release's stop
//! stage clears the bus mastering of the function the environment probed,
//! which the environment's port at its address shows the start to control,
//! with its read-back. The driver's close, which runs at an exit through
//! the C library's exit alone, frees the function's queues and neither
//! resets the function nor clears its bus mastering. A start whose
//! caller's check unwinds runs no release and leaves the port unclosed,
//! and its function ends with that close alone. That process stops no
//! function ahead of its exit. The release of each of the two others stops
//! its function, the port where it attached and else the function the
//! environment probed. A port's stop that gives no proof asks the case's
//! supervisor, which fails the run, and a clear that gives no proof holds
//! the release, which fails the case: either way its process exits with
//! no proof that the function stopped. In
//! no-IOMMU mode a process's exit is no proof that a function's DMA
//! stopped, so all three failed-start cases start only where the host
//! shows the recorded function itself under an IOMMU: the function stands
//! on `vfio-pci`, its kernel lists an IOMMU unit, and the function's own
//! VFIO group is that kind's and no no-IOMMU group. Where the host shows
//! the function under none, or the
//! reading cannot be made, each fails behind its record's read and ahead
//! of the environment's start, with no function probed. The recovery
//! test resets the device and
//! runs only with `KESTRIKE_ALLOW_RESET=1`, under separate approval.
//!
//! Every other case on a device starts through the shared runner, which
//! calls the bring-up itself under a configuration that admits a host with
//! no IOMMU. The runner keeps the direct caller's rule of the bring-up by
//! the function's stop: it claims the recorded function ahead of its
//! start. Under that claim a start that its registration, its caller's
//! attach or its port's attach refuses has the function shown stopped
//! inside its release, at the port's stop stage, ahead of everything the
//! release gives back, or its release is held there. Where the start
//! ends otherwise at or behind its environment's native
//! initialization with no stop of the port proven, by a refused stage, a
//! held release or an unwind, the runner has the function's bus mastering shown
//! off before the case fails, as a hosted start does where its bring-up
//! returns. Where that is not shown, the case's thread parks for good in
//! place of failing, through the storage side's `hold`: the park attempts
//! its notice on standard error at once and again 60 seconds behind the
//! return of each attempt, for as long as the process lives, and
//! the process keeps its memory and its lock until the host is contained
//! from outside. Where the host refuses the thread's timed wait, the
//! thread keeps its custody and makes no later attempt until its park
//! returns. The runner's claim and its reading are the network
//! function's alone: it claims over its start's inventory with no
//! controller recorded, a controller beside the port is its role's stage
//! to stop, and the runner shows nothing of that stop.
//!
//! An owner case, which the hardware lane asks to close by SIGTERM, takes
//! [`IgnoredTerm`] ahead of its start: from there to the end of its
//! process the signal is ignored outside its serving loop, so the lane's
//! request ends no owner that drains, tears down, reads its function's
//! stop, holds, or has returned and not yet exited.

use std::cell::RefCell;
use std::ffi::{CStr, CString};
use std::net::Ipv4Addr;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use super::client::{Client, ClientMemory, SessionState};
use super::client_namespace::ClientRequests;
use super::datagram::{
    DatagramError, Datagrams, FRAME_OVERHEAD, HEADER_LEN, Outgoing, Payload, PeerId,
};
use super::fetch::{FragmentLease, Outcome, Releases};
use super::frame::{Header, encode_with_body_crc};
use super::geometry::FRAGMENT_LEN;
use super::link::{Faults, LinkEnd, Net, network};
use super::owner::{Bundle, Keys, Owner};
use super::owner_tests::{
    OWNER, PRINCIPALS, TestOwner, client, client_config, drive, entries, key, payload,
    pool as owner_pool, start,
};
use super::packet::{PacketPool, PacketPoolError};
use super::requests::{RequestId, RequestTable};
use super::serving::Serving;
use super::upload::{UploadCore, UploadOutcome};
use super::upload_tests::ready_core;
use crate::bind::{Mappings, OwnerLock};
use crate::native::mock::{self, Forged, MockPort, iova};
use crate::native::registration_tests::Recorder;
use crate::native::{
    ArenaRegistration, BUS_MASTER, Burst, CAUSE_TURNS, CallerStage, Dataplane, DataplaneConfig,
    DataplaneError, DeviceStopped, DmaPolicy, EnaPort, Ended, Handoff, Link, MarkKeeper, Native,
    OpsReport, Port, PortError, RecoveryStage, RecoveryWatch, ReleaseStage, Returned, Role, Stages,
    StartError, StartupReport, Station, StopFailure, Supervisor, Unregistered, Watchdog, Wire,
    bring_up, ignore_write_signals, in_reach, run, watched,
};
use crate::storage::device::connect::hold;
use crate::storage::owner_fixture::{
    Device, SimControl, TestPlatform, arena_on, heap_storage_on, publish,
};
use crate::storage::{
    Buffer, BufferArena, BufferConfig, Crc32c, EngineBudget, HugepageSize, NodeMask, Platform,
    PoolKind, PoolSpec,
};

pub(super) const OWNER_PORT: u16 = 7000;
pub(super) const CLIENT_PORT: u16 = 9000;
const RECEIVE: u32 = 1024;
const RESERVE: u32 = 600;
pub(super) const BATCH: usize = 8;
pub(super) const PATIENCE: Duration = Duration::from_secs(60);
/// The body sizes of the served objects, each keyed `key(n)` for its position `n` from 1, with 48 bytes of metadata.
const BODIES: [usize; 3] = [8_192, 15_743, 241_011];
const METADATA: usize = 48;
/// Rounds of the three GETs: enough data frames that the receive buffers recycle many times over.
const ROUNDS: usize = 25;

/// The recovery deadline of a burst over the device: the role's
/// `KESTRIKE_RECOVERY_DEADLINE_MS`, which every reset case's manifest entry
/// declares, else 30 seconds for a case that runs no deliberate reset.
fn recovery_deadline() -> Duration {
    std::env::var("KESTRIKE_RECOVERY_DEADLINE_MS").map_or(Duration::from_secs(30), |text| {
        Duration::from_millis(
            text.parse()
                .expect("the recovery deadline is a whole number of milliseconds"),
        )
    })
}

/// The recovery watch a burst the case builds itself arms each episode with:
/// [`recovery_deadline`] over a supervisor that panics on containment, so
/// the interrupted recovery loses the link and the test's link assertions
/// fail.
pub(super) fn recovery_watch() -> RecoveryWatch {
    RecoveryWatch::new(recovery_deadline(), Arc::new(Unexpected))
}

/// Containment the tests never expect: a request fails the run. A request
/// made while its thread unwinds returns: a second panic there aborts the
/// process, ahead of the shared runner's reading of the function, and the
/// unwind in flight fails the run. The port that asks keeps its stop
/// unproven, so no caller reads a stop from the return.
pub(crate) struct Unexpected;

impl Supervisor for Unexpected {
    fn contain(&self) {
        if std::thread::panicking() {
            return;
        }
        panic!("containment requested");
    }
}

/// The read, receive-write and maintenance buffers the volume needs, and the packet kinds, on 2 MiB pages.
pub(super) const POOLS: [PoolSpec; 6] = [
    PoolSpec {
        kind: PoolKind::ReadResponse,
        count: 64,
        buffer_len: 16 << 10,
    },
    PoolSpec {
        kind: PoolKind::ReceiveWrite,
        count: 8,
        buffer_len: 16 << 10,
    },
    PoolSpec {
        kind: PoolKind::Maintenance,
        count: 1,
        buffer_len: 16 << 10,
    },
    PoolSpec {
        kind: PoolKind::PacketReceive,
        count: RECEIVE,
        buffer_len: 16 << 10,
    },
    PoolSpec {
        kind: PoolKind::Reservation,
        count: 2,
        buffer_len: 4096,
    },
    PoolSpec {
        kind: PoolKind::PacketHeader,
        count: 512,
        buffer_len: 4 << 10,
    },
];

fn object(n: usize) -> Vec<u8> {
    payload(METADATA + BODIES[n], 0x4b50 + n as u64)
}

/// The mappings of the state directory whose `mappings` file
/// `KESTRIKE_MAPPINGS` names, with that directory's lock. Only root or the
/// running user may write the state directory and each of its ancestors,
/// the rule the binder holds the directory to before it writes the record,
/// so no other user can replace the record's entry or the lock's. The file
/// itself is read through [`locked`], which admits it by its owner and its
/// mode. Neither check proves anything of the record's contents.
pub(super) fn mappings() -> (Mappings, &'static mut OwnerLock) {
    let path =
        std::env::var("KESTRIKE_MAPPINGS").expect("set KESTRIKE_MAPPINGS; see the module docs");
    let path = Path::new(&path);
    private_parent(path).unwrap_or_else(|directory| {
        panic!("{directory:?} on the mappings path is writable by another user")
    });
    locked(path, || {})
}

/// Checks that only root or the running user can write `path`'s directory,
/// the working directory for a bare name, and each of its ancestors, as
/// [`crate::bind::private_state_dir`] defines it, so no other user can
/// replace an entry on the path between this check and the file's use.
///
/// # Errors
///
/// The first directory on the path that fails the check.
pub(super) fn private_parent(path: &Path) -> Result<(), std::path::PathBuf> {
    let parent = match path.parent() {
        Some(parent) if parent.as_os_str().is_empty() => Path::new("."),
        Some(parent) => parent,
        None => path,
    };
    // SAFETY: reads the effective user ID.
    crate::bind::private_state_dir(parent, unsafe { libc::geteuid() })
}

/// The lock of the directory that holds `path`, and the mappings read
/// through it, so the record a case starts its dataplane from is the one
/// its lock serializes. `locked` requires `path` to name that directory's
/// `mappings` entry, and the read returns the locked directory's record
/// when the state path changes after the lock's acquisition.
/// `ahead_of_the_read` runs after the lock's acquisition and before the
/// read. In both path-redirection cases, `ahead_of_the_read` replaces the
/// state path with either the stand-in directory or a symlink to it. The
/// process retains the directory lock only after a successful read.
///
/// The read admits the file it opened only where root or the running user
/// owns it and it holds no write bit for its group or for others, the rule
/// the hosted start holds the same file to, through the bind module's one
/// function, since the record chooses the functions the environment
/// probes as root. This is an admission by owner
/// and mode at the read: it rules out neither root, nor the file's owner,
/// nor a writer that opened the file while its mode still let it.
///
/// The lock is the process's from here on. A case that unwinds, or whose
/// release held, leaves the device with this process, and the bring-up has
/// its caller keep the lock for the life of the process then; a hardware
/// case is one process, which starts one dataplane.
fn locked(path: &Path, ahead_of_the_read: impl FnOnce()) -> (Mappings, &'static mut OwnerLock) {
    assert!(
        crate::soak::names_mappings(path),
        "KESTRIKE_MAPPINGS names the state directory's `mappings` file"
    );
    let lock = OwnerLock::acquire(path.parent().unwrap()).unwrap();
    ahead_of_the_read();
    let trusted = crate::bind::Trusted::read(crate::bind::fixture::euid()).unwrap();
    let mappings = lock
        .mappings_where(|entry| crate::bind::owned(entry, trusted))
        .unwrap();
    (mappings, Box::leak(Box::new(lock)))
}

/// The hardware cases' record is the `mappings` entry of the directory
/// their lock holds: a path that names another entry of that directory is
/// refused though the entry holds a valid record, the entry itself reads
/// back, and the lock stays held once the case let go of it.
/// A bare `mappings`, whose parent is the empty path, names the entry of
/// the working directory: on a thread whose own working directory is the
/// state directory, the fixture reads `mappings` while holding that
/// directory's lock.
#[test]
fn the_fixture_reads_the_locked_directorys_mappings_and_keeps_the_lock() {
    use crate::bind::fixture::in_own_working_directory;
    use crate::bind::mappings_tests::sample;
    let record = sample(None);
    for bare in [false, true] {
        let state = crate::scratch::own_dir(&std::env::temp_dir(), "ena-fixture", 0o700);
        record.write(&state.join("mappings")).unwrap();
        sample(Some("another-driver"))
            .write(&state.join("other"))
            .unwrap();
        let other = std::panic::catch_unwind(|| locked(&state.join("other"), || {}).0);
        assert!(other.is_err(), "another entry's record was read: {other:?}");
        let mut read = None;
        if bare {
            in_own_working_directory(|| {
                std::env::set_current_dir(&state).unwrap();
                read = Some(locked(Path::new("mappings"), || {}).0);
            });
        } else {
            read = Some(locked(&state.join("mappings"), || {}).0);
        }
        let second = OwnerLock::acquire(&state).map(drop);
        std::fs::remove_dir_all(&state).unwrap();
        assert_eq!(read.as_ref(), Some(&record), "a bare name: {bare}");
        assert_eq!(
            second.map_err(|error| error.kind()),
            Err(std::io::ErrorKind::WouldBlock),
            "a bare name: {bare}: the directory's lock is the process's behind the fixture's return"
        );
    }
}

/// The hardware cases' state directory is one that only root or the running
/// user can write: a directory with a write bit for others is refused at
/// that directory, and a bare `mappings` is checked as the working
/// directory's entry.
#[test]
fn the_fixture_refuses_a_state_directory_another_user_can_write() {
    use crate::bind::fixture::in_own_working_directory;
    use std::os::unix::fs::PermissionsExt;
    let scratch = crate::scratch::own_dir(&std::env::temp_dir(), "ena-fixture", 0o700);
    let shared = scratch.join("shared");
    std::fs::create_dir(&shared).unwrap();
    std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o777)).unwrap();
    let named = private_parent(&shared.join("mappings"));
    let mut bare = None;
    in_own_working_directory(|| {
        std::env::set_current_dir(&shared).unwrap();
        bare = Some(private_parent(Path::new("mappings")));
    });
    std::fs::remove_dir_all(&scratch).unwrap();
    assert_eq!(
        named,
        Err(shared),
        "a directory others can write is refused at that directory"
    );
    assert_eq!(
        bare,
        Some(Err(std::path::PathBuf::from("."))),
        "a bare name is checked as the working directory's entry"
    );
}

#[test]
fn the_fixture_leaves_the_lock_with_no_holder_behind_a_failed_read() {
    let empty = crate::scratch::own_dir(&std::env::temp_dir(), "ena-fixture", 0o700);
    let live = crate::bind::fixture::Live::enter();
    let read = std::panic::catch_unwind(|| locked(&empty.join("mappings"), || {}).0);
    let second = OwnerLock::acquire(&empty).map(drop);
    drop(live);
    std::fs::remove_dir_all(&empty).unwrap();
    assert!(
        read.is_err(),
        "a directory with no `mappings` entry gave a record: {read:?}"
    );
    assert_eq!(
        second.map_err(|error| error.kind()),
        Ok(()),
        "the directory's lock has no holder behind the failed read"
    );
}

/// The fixture admits the `mappings` file it opened by that file's mode:
/// in a private leaf directory below the crate's checked scratch base, a
/// file with a write bit for its group or for others is refused and leaves
/// the directory's lock with no holder, and a file of mode 600 with the
/// same record reads back with the lock kept. The case calls [`locked`]
/// and not [`private_parent`], which holds the state directory's rule, and
/// the running user owns each file it makes: it shows neither the
/// directory's rule nor the owner half of the file's rule. A fixture that
/// read the file under no rule of mode would return the record in both
/// refused rows and keep their locks.
#[test]
fn the_fixture_refuses_a_mappings_file_another_user_can_write() {
    use crate::bind::mappings_tests::sample;
    use std::io::ErrorKind::WouldBlock;
    use std::os::unix::fs::PermissionsExt;
    let record = sample(None);
    let base = crate::bind::fixture::temp_base();
    let live = crate::bind::fixture::Live::enter();
    for (bits, admitted) in [(0o620, false), (0o602, false), (0o600, true)] {
        let state = crate::scratch::own_dir(&base, "ena-fixture", 0o700);
        let file = state.join("mappings");
        record.write(&file).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(bits)).unwrap();
        let read = std::panic::catch_unwind(|| locked(&file, || {}).0).ok();
        let second = OwnerLock::acquire(&state).map(drop);
        std::fs::remove_dir_all(&state).unwrap();
        let expected = if admitted {
            (Some(&record), Err(WouldBlock))
        } else {
            (None, Ok(()))
        };
        assert_eq!(
            (read.as_ref(), second.map_err(|error| error.kind())),
            expected,
            "a `mappings` file of mode {bits:o}: the record read, and a second take of the lock"
        );
    }
    drop(live);
}

/// Three distinct valid `mappings` records tell the fixture's read apart.
/// The state directory holds the first ahead of the lock; behind the lock
/// the state path names a stand-in that holds the second, and the locked
/// directory's entry is replaced with the third. The fixture returns the
/// third: a read ahead of the lock gives the first, and a read through the
/// state path behind it the second. The lock the fixture keeps is that
/// directory's too: a second acquisition of it would block, and the
/// stand-in has no holder.
#[test]
fn the_fixture_reads_the_locked_directorys_mappings_behind_a_re_pointed_state_path() {
    use crate::bind::mappings_tests::sample;
    use std::os::unix::fs::{DirBuilderExt, symlink};
    let [ahead, other, behind] = [None, Some("another-driver"), Some("a-later-driver")].map(sample);
    for (row, link) in [
        ("a link to a stand-in", true),
        ("a stand-in directory", false),
    ] {
        let scratch = crate::scratch::own_dir(&std::env::temp_dir(), "ena-fixture", 0o700);
        let [state, aside, stand_in] =
            ["state", "aside", "stand-in"].map(|name| scratch.join(name));
        for (directory, held) in [(&state, &ahead), (&stand_in, &other)] {
            std::fs::DirBuilder::new()
                .mode(0o700)
                .create(directory)
                .unwrap();
            held.write(&directory.join("mappings")).unwrap();
        }
        let mut named = None;
        let (read, _) = locked(&state.join("mappings"), || {
            std::fs::rename(&state, &aside).unwrap();
            if link {
                symlink(&stand_in, &state).unwrap();
            } else {
                std::fs::rename(&stand_in, &state).unwrap();
            }
            behind.write(&aside.join("mappings")).unwrap();
            named = Some(Mappings::read(&state.join("mappings")));
        });
        let kept = OwnerLock::acquire(&aside).map(drop);
        let replacement = if link { &stand_in } else { &state };
        let free = OwnerLock::acquire(replacement).map(drop);
        std::fs::remove_dir_all(&scratch).unwrap();
        assert_eq!(
            named.unwrap().unwrap(),
            other,
            "{row}: the premise: the path names the stand-in's record"
        );
        assert_ne!(ahead, behind, "{row}: the premise: the entry changed");
        assert_eq!(read, behind, "{row}");
        assert_eq!(
            kept.map_err(|error| error.kind()),
            Err(std::io::ErrorKind::WouldBlock),
            "{row}: the fixture keeps the lock of the directory it read"
        );
        assert_eq!(
            free.map_err(|error| error.kind()),
            Ok(()),
            "{row}: the stand-in's lock has no holder"
        );
    }
}

pub(super) fn peer() -> Ipv4Addr {
    std::env::var("KESTRIKE_PEER")
        .expect("set KESTRIKE_PEER; see the module docs")
        .parse()
        .unwrap()
}

pub(super) fn now_us(start: Instant) -> u64 {
    u64::try_from(start.elapsed().as_micros()).unwrap()
}

/// What every role starts its dataplane with: the pools on 2 MiB pages of
/// node 0, this host's base `port` and its `peers`, on a host the no-IOMMU
/// allowlist admits.
fn config(port: u16, peers: &[(Ipv4Addr, u16)]) -> DataplaneConfig<'_> {
    DataplaneConfig {
        arena: BufferConfig {
            hugepage: HugepageSize::TwoMiB,
            nodes: NodeMask::from_nodes(&[0]).unwrap(),
            pools: &POOLS,
        },
        receive: RECEIVE,
        reserve: RESERVE,
        descriptors: 256,
        batch: BATCH,
        port,
        hugepage_dir: Path::new("/dev/hugepages"),
        dma: DmaPolicy {
            allow_no_iommu: true,
        },
        recovery: recovery_deadline(),
        teardown: Duration::from_secs(60),
        peers,
    }
}

/// The started port's checks every role makes: low-latency placement with a
/// nonzero push prefix, the qualified MTU and segments, the receive ring
/// within the receive reserve, and every DMA page verified.
fn check_report(report: &StartupReport) {
    eprintln!("startup report:\n{report}");
    let port = &report.port;
    assert!(port.llq.push > 0, "low-latency placement pushes a prefix");
    assert_eq!((port.mtu, port.segments), (9001, 3));
    assert!(u32::from(port.rx_ring) + BATCH as u32 <= RESERVE);
    assert_eq!(
        report.dma.verified_pages,
        report.dma.extent / report.dma.page_size
    );
}

/// The rule a teardown holds the ops reports of its three packet pools to,
/// behind the port's proven stop and ahead of the pools' release. Under
/// either rule no pool counts a stray buffer, and neither the header pool
/// nor the receive pool refused a take.
#[derive(Debug, Clone, Copy)]
pub(super) enum PoolRule {
    /// The payload pool refused no take either: no send of the caller met an
    /// empty descriptor stack.
    Strict,
    /// The payload pool refused at most `exhausted` takes, the count of
    /// datagrams the caller's transport did not build for want of a header
    /// buffer, a descriptor or a source reference. A datagram whose take
    /// finds the descriptor stack empty is not built, at one refused take and
    /// one count of `exhausted`, so a sender with no pacer meets the stack's
    /// bound as pressure, and a refusal above that count is a take no send of
    /// the transport made.
    Pressure { exhausted: u64 },
}

impl PoolRule {
    /// Holds the reports of the header, the payload and the receive pool, in
    /// that order, to this rule.
    ///
    /// # Errors
    ///
    /// The first pool whose report the rule refuses, by its name, with the
    /// report and the most refused takes the rule accepts of that pool.
    pub(super) fn check(self, [header, payload, receive]: [OpsReport; 3]) -> Result<(), String> {
        let pressure = match self {
            Self::Strict => 0,
            Self::Pressure { exhausted } => exhausted,
        };
        for (name, report, accepted) in [
            ("header", header, 0),
            ("payload", payload, pressure),
            ("receive", receive, 0),
        ] {
            if report.stray != 0 || report.refused > accepted {
                return Err(format!(
                    "the {name} pool ends with {report:?}, where a teardown accepts no stray buffer \
                     and at most {accepted} refused takes"
                ));
            }
        }
        Ok(())
    }
}

/// The role's stage with the page-edge check behind its own check: over the
/// verified registration and ahead of the receive view, the pools and the
/// port's start, so a wrong translation at a page edge fails the case while
/// the device holds no descriptor.
struct Edges<'c, C>(&'c mut C);

impl<C: CallerStage<TestPlatform>> CallerStage<TestPlatform> for Edges<'_, C> {
    type Error = C::Error;

    /// The role is the wrapped stage's: the page-edge check brings no device.
    fn brings_device(&self) -> bool {
        self.0.brings_device()
    }

    fn attach(&mut self, registration: &mut ArenaRegistration<'_>) -> Result<(), C::Error> {
        self.0.attach(registration)
    }

    fn check(
        &mut self,
        registration: &ArenaRegistration<'_>,
        arena: &BufferArena<TestPlatform>,
    ) -> Result<(), C::Error> {
        self.0.check(registration, arena)?;
        check_page_edges(registration, arena);
        Ok(())
    }

    fn stop(&mut self) -> Result<Option<DeviceStopped>, C::Error> {
        self.0.stop()
    }

    fn holds(&self, bdf: &str) -> bool {
        self.0.holds(bdf)
    }

    fn detach(&mut self, undone: &Unregistered<'_>) -> Result<(), C::Error> {
        self.0.detach(undone)
    }

    fn completed(&mut self, stage: crate::native::Stage) {
        self.0.completed(stage);
    }

    fn ahead_of_arena_release(&mut self, view: bool) {
        self.0.ahead_of_arena_release(view);
    }
}

/// The page-edge wrapper answers for its role as the stage it wraps does:
/// a stage that brings its device, and the unit stage, which brings none.
/// The shared runner reads the wrapper's answer to choose the record a
/// start is over.
///
/// The case rejects a wrapper that keeps the trait's default: it answers
/// for a stage with its controller that the stage brings none, and the
/// runner then starts an owner's stage over the record with no
/// controller.
#[test]
fn the_page_edge_wrapper_answers_for_its_role_as_the_stage_it_wraps_does() {
    /// A stage that says it brings its device and does nothing else.
    struct Brings;

    impl CallerStage<TestPlatform> for Brings {
        type Error = std::convert::Infallible;

        fn brings_device(&self) -> bool {
            true
        }

        fn attach(&mut self, _: &mut ArenaRegistration<'_>) -> Result<(), Self::Error> {
            Ok(())
        }

        fn check(
            &mut self,
            _: &ArenaRegistration<'_>,
            _: &BufferArena<TestPlatform>,
        ) -> Result<(), Self::Error> {
            Ok(())
        }

        fn stop(&mut self) -> Result<Option<DeviceStopped>, Self::Error> {
            Ok(None)
        }

        fn detach(&mut self, _: &Unregistered<'_>) -> Result<(), Self::Error> {
            Ok(())
        }
    }

    assert!(
        Edges(&mut Brings).brings_device(),
        "a stage that brings its device"
    );
    assert!(
        !Edges(&mut ()).brings_device(),
        "the unit stage brings none"
    );
}

/// One host's dataplane through the one bring-up, with `caller` as the
/// role's stage, for `body`. On the way up it checks the page edges behind
/// the role's own check, and ahead of the body the started port's report.
///
/// `body` hands the port back, running or stopped through [`Port::stop`],
/// with the stop's proof still the port's: a body that took the proof holds
/// the release at the port's stop. `served` then stops a port that came
/// back running and leaves a stopped port as it is, since a repeated stop
/// writes the function's command register again and a failed write would
/// lose the proven stop. Either way its checks stand between the proven
/// stop and the pools' release, where the release has no place for them:
/// every buffer the device held came back through the pools' ops, and the
/// packet kinds hold only what the application still leases. The role's
/// stage therefore gives its stop proof with the port's DMA already off,
/// and no case hands the release a transport or a running port. The pools'
/// ops reports are held to [`PoolRule::Strict`].
///
/// The release then runs to its end: the role's stop proof, the port's
/// proof, the receive, header and payload pools, the registration's undo,
/// the port's close, the role's detach, the environment's finish, the
/// view's drop and the arena's release, in that order. One teardown
/// watchdog of 60 seconds covers the undo, the port's close, the role's
/// detach and the environment's finish together: a stage of those four
/// does not run once it expired, the release then holds, and the case
/// fails.
///
/// # Panics
///
/// When a stage refuses the start or the release holds, with the start's
/// error and the release's outcome. A check that fails inside the start,
/// the body's assertions among them, unwinds out of the bring-up, which
/// then runs no release stage. Where the start entered its environment's
/// native initialization, each of these leaves the call only behind the
/// function's bus mastering shown off with no request of its own pending,
/// by [`stopped_or_held`]: where it is not shown, the call neither returns
/// nor unwinds.
pub(super) fn served<C>(
    mappings: &Mappings,
    lock: &OwnerLock,
    (port, peers): (u16, &[(Ipv4Addr, u16)]),
    supervisor: Arc<dyn Supervisor>,
    caller: &mut C,
    body: impl for<'b, 'e> FnOnce(Dataplane<'b, 'e, TestPlatform>, &mut C) -> EnaPort<'e>,
) where
    C: CallerStage<TestPlatform>,
    C::Error: std::fmt::Debug,
{
    served_under(
        mappings,
        lock,
        (port, peers),
        supervisor,
        caller,
        |dataplane, caller| (body(dataplane, caller), PoolRule::Strict),
    );
}

/// [`served`] with the pools' ops reports held to the rule `body` hands back
/// beside the port.
///
/// # Panics
///
/// As [`served`] does, and where the rule refuses a pool's ops report, with
/// the rule's refusal, behind the port's proven stop and ahead of the pools'
/// release.
pub(super) fn served_under<C>(
    mappings: &Mappings,
    lock: &OwnerLock,
    (port, peers): (u16, &[(Ipv4Addr, u16)]),
    supervisor: Arc<dyn Supervisor>,
    caller: &mut C,
    body: impl for<'b, 'e> FnOnce(Dataplane<'b, 'e, TestPlatform>, &mut C) -> (EnaPort<'e>, PoolRule),
) where
    C: CallerStage<TestPlatform>,
    C::Error: std::fmt::Debug,
{
    stopped_or_held(
        &mut Native::default(),
        &config(port, peers),
        (mappings, Some(lock)),
        supervisor,
        TestPlatform::linux(),
        &mut Edges(caller),
        |dataplane, stage| {
            check_report(&dataplane.startup);
            let (pools, arena) = (dataplane.pools, dataplane.arena);
            let (mut port, rule) = body(dataplane, &mut *stage.0);
            port.stop_once().expect("the port's DMA stop is proven");
            let reports = pools.map(|pool| pool.report());
            if let Err(refusal) = rule.check(reports) {
                panic!("{refusal}");
            }
            for kind in [PoolKind::PacketReceive, PoolKind::PacketHeader] {
                let report = arena.report(kind);
                assert_eq!(
                    (report.posted, report.nic_held),
                    (0, 0),
                    "{kind:?} {report:?}"
                );
            }
            (Returned::Port(port), ())
        },
    );
}

/// The notice of a case's thread that parks because its start ended with
/// its network function in reach: the line its park attempts, at once and
/// again 60 seconds behind the return of each attempt. The line is the
/// same where no clear was made, because no port
/// showed the start to control the function, where a clear was made
/// and did not read back, and where bus mastering read off and a request
/// of the function's own stayed pending or could not be read.
const HELD_IN_REACH: &str = "the hardware case's network function may still reach memory: no stop of its port is proven, and the function is not shown stopped, its bus mastering off and no request of its own pending";

/// The shared runner's one start over `stages`, with `caller` as the
/// role's stage, for `body`: it returns the body's value behind a release
/// that ran to its end.
///
/// THE DIRECT CALLER'S RULE: the runner calls the bring-up itself, and its
/// roles' configuration admits a host with no IOMMU, so it keeps the rule
/// by the function's stop. It claims the recorded function ahead of the
/// bring-up, by the stages' own claim, over a copy of the start's
/// inventory that records no controller: that claim refuses an inventory
/// that records a storage controller, and the runner's claim is the
/// network function's alone. The bring-up runs over the whole inventory
/// where `caller` brings its device, and over that copy where it brings
/// none, which is a client's stage: its environment is then given the
/// port's address alone.
/// Under that claim a start that its registration, its caller's attach or
/// its port's attach refuses is asked for the function's stop inside the
/// bring-up's release, at the port's stop stage, ahead of everything that
/// release gives back, and a stop that is not shown holds the release
/// there. Where the bring-up's call ends, the runner
/// asks whether the function is in reach, by the reading a hosted start
/// makes where its bring-up returns ([`in_reach`]): nothing is asked for a
/// start that ended ahead of its environment's native initialization,
/// whose release shows the port's stop proven or whose release asked the
/// claim's stop itself, and every other end gets
/// the stages' checked stop, once. An unwind out of the bring-up returns
/// no release to read and tells nothing of where it began, so it is read
/// as one behind the probe with no stop proven, and gets the stages'
/// stop whether or not its release had asked one. Where the stop is not
/// shown, the calling thread parks for good with [`HELD_IN_REACH`] as its
/// notice, and so keeps the process and what it holds: the device may
/// still write memory that an exit would hand back. Where it is shown, the
/// start ends as its own outcome says.
///
/// THE CASE'S OWN WRITE ENDS NOTHING: ahead of its claim the runner sets
/// the write signals ignored for the process ([`ignore_write_signals`]).
/// The hardware lane starts a case with its output in regular files and
/// with `SIGXFSZ` at its default action, under which a write at the file
/// size limit ends the process with no unwind: with the function live,
/// ahead of the reading above and of the hold. Behind the call such a
/// write fails, and the failure takes the error's or the unwind's path
/// through that reading.
///
/// The claim and the reading are the network function's alone. A
/// controller beside the port, as a volume owner's, is its stage's to
/// stop, and the runner reads nothing of it: where an unwind skips that
/// stage's stop, or the stop refuses, the start still ends as its outcome
/// says, with the controller's stop unproven. Under the runner's claim
/// the release makes no stop of the functions the environment was
/// allowed: its port's stop stage speaks of the network function alone,
/// so the release shows nothing of that controller either.
///
/// # Panics
///
/// Where the kernel refuses a write signal's ignore action, ahead of the
/// claim. Where the claim refuses, ahead of every stage, with the claim's
/// refusal.
/// Behind the reading above: where a stage refused the start, with the
/// start's error and the release's outcome; where the release held, with
/// the held release; and where the bring-up unwound, with that unwind's
/// own payload.
pub(crate) fn stopped_or_held<P, S, C, R>(
    stages: &mut S,
    config: &DataplaneConfig<'_>,
    (mappings, mark): (&Mappings, Option<&OwnerLock>),
    supervisor: Arc<dyn Supervisor>,
    platform: P,
    caller: &mut C,
    body: impl for<'b, 'e> FnOnce(Dataplane<'b, 'e, P>, &mut C) -> (Returned<'b, 'e>, R),
) -> R
where
    P: Platform,
    S: Stages<P>,
    C: CallerStage<P>,
    C::Error: std::fmt::Debug,
{
    ignore_write_signals().expect("the write signals accept the ignore action");
    // The claim is the network function's alone, and the stages' claim refuses an inventory that records a storage controller: the runner claims over the start's inventory with no controller recorded. A stage that brings its device starts over the inventory whole, and one that brings none over the record the claim was made over.
    let network = Mappings {
        nvme: None,
        ..mappings.clone()
    };
    if let Err(refused) = Stages::<P>::claim(stages, &network) {
        panic!("the claim of the network function refused: {refused:?}");
    }
    let inventory = if caller.brings_device() {
        mappings
    } else {
        &network
    };
    let mut budget = EngineBudget::unlimited();
    let ended = catch_unwind(AssertUnwindSafe(|| {
        run(
            &mut *stages,
            config,
            inventory,
            mark,
            None,
            supervisor,
            None,
            platform,
            &mut budget,
            caller,
            body,
        )
    }));
    let unstopped = match &ended {
        Ok(Ended { body, release }) => in_reach(body.as_ref().err(), release, || {
            Stages::<P>::stop_function(stages)
        }),
        Err(_) => Stages::<P>::stop_function(stages).is_err(),
    };
    if unstopped {
        hold(HELD_IN_REACH);
    }
    let Ended { body, release } = ended.unwrap_or_else(|panic| resume_unwind(panic));
    let value = body.unwrap_or_else(|error| panic!("the start failed at {error:?}: {release:?}"));
    if let Err(held) = release {
        panic!("the release held: {held:?}");
    }
    value
}

/// An owner case's SIGTERM outside its serving loop: ignored, from where
/// the case takes this ahead of its start to the end of its process.
///
/// The hardware lane asks an owner that printed its readiness to close by
/// sending it SIGTERM. The body's serving guard ([`Serving`]) holds the
/// close handler for its loop alone and puts back the action it found at
/// the loop's end, ahead of the drain and the teardown. With the default
/// action there, a SIGTERM that arrives behind the loop ends the process
/// while its port may still run, or while the runner's thread is parked
/// because the function's stop was not shown. Behind this value's making
/// the action the serving guard finds and puts back is ignore, so the
/// drain, the teardown, the runner's reading of the function's stop and a
/// hold all stand where the signal ends nothing. The lane then waits out
/// the case's grace, stops the process's group and asks its controller to
/// contain the case; it kills the group only on that controller's word.
///
/// Nothing puts the earlier action back, and the value holds nothing. The
/// lane may send its request for as long as the case's process runs, and
/// the process still runs behind the case's frame, through its report to
/// its exit: an action put back there would let the request end, by the
/// signal, an owner that stopped its port and tore down in order. A second
/// value sets the same action again, and no order of drops changes it.
///
/// A client case takes none: its manifest entry declares no close by
/// SIGTERM, and there the signal is an operator's act.
pub(super) struct IgnoredTerm(());

impl IgnoredTerm {
    /// Sets SIGTERM's action to ignore for the rest of the process's life,
    /// under the serving module's claim, which no serving guard holds
    /// ahead of the case's start.
    ///
    /// # Panics
    ///
    /// Where a serving guard or another claim holds SIGTERM, and where the
    /// kernel refuses the action.
    pub(super) fn outside_serving() -> Self {
        let _claim = Serving::claimed().expect("no serving loop runs ahead of the owner's start");
        // SAFETY: `action` is a zeroed `sigaction` whose handler and mask are set before the call, and a null old action is valid.
        let set = unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = libc::SIG_IGN;
            libc::sigemptyset(&mut action.sa_mask);
            libc::sigaction(libc::SIGTERM, &action, std::ptr::null_mut())
        };
        assert_eq!(set, 0, "SIGTERM accepts the ignore action");
        Self(())
    }
}

/// The handler of the process's SIGTERM action.
fn sigterm_handler() -> libc::sighandler_t {
    // SAFETY: a zeroed `sigaction` is a valid out-parameter, and a null new action reads the disposition and changes nothing.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        assert_eq!(
            libc::sigaction(libc::SIGTERM, std::ptr::null(), &mut action),
            0
        );
        action.sa_sigaction
    }
}

const IGNORED_TERM: &str = concat!(
    "net::ena_hardware_tests::",
    "an_owner_s_sigterm_ends_nothing_outside_its_serving_loop",
);

/// An owner case that takes [`IgnoredTerm`] ahead of its start has SIGTERM
/// ignored on both sides of its serving loop, behind its own frame, and
/// the close handler inside the loop: the action reads ignore ahead of the
/// loop; inside the loop a raised SIGTERM sets the close request; behind
/// the serving guard's drop the action reads ignore again, and a SIGTERM
/// raised there leaves the process standing; behind the frame that took
/// the value the action still reads ignore, and a SIGTERM raised there
/// leaves the process standing too. The case runs in a process of its own,
/// where it first plants the default action, the one that ends a process.
///
/// The case rejects an owner whose SIGTERM action is the default behind
/// its serving loop, as it is with no such value: the signal raised there
/// ends the case's process, and the hardware lane's close request ends an
/// owner that drains, tears down or holds its function. Its last reading
/// rejects a value that puts the action it found back where the owner's
/// frame ends: the lane's request then ends, by the signal, a process
/// whose case has returned and that has not yet exited.
#[test]
fn an_owner_s_sigterm_ends_nothing_outside_its_serving_loop() {
    crate::exact_child::run(IGNORED_TERM, Duration::from_secs(30), || {
        // SAFETY: `SIG_DFL` selects the kernel's default action for SIGTERM alone.
        let planted = unsafe { libc::signal(libc::SIGTERM, libc::SIG_DFL) };
        assert_ne!(planted, libc::SIG_ERR, "SIGTERM accepts the default action");
        {
            let _term = IgnoredTerm::outside_serving();
            assert_eq!(sigterm_handler(), libc::SIG_IGN, "ahead of the loop");
            let mut serving = Serving::start(Duration::from_secs(600));
            let inside = sigterm_handler();
            assert!(
                inside != libc::SIG_IGN && inside != libc::SIG_DFL,
                "inside the loop the action is the close handler"
            );
            // SAFETY: raises SIGTERM on this thread, which the close handler takes.
            assert_eq!(unsafe { libc::raise(libc::SIGTERM) }, 0);
            assert!(!serving.keep(), "the loop ends on the request");
            drop(serving);
            assert_eq!(sigterm_handler(), libc::SIG_IGN, "behind the loop");
            // SAFETY: raises SIGTERM on this thread, where the action is ignore; the default action would end the process here.
            assert_eq!(unsafe { libc::raise(libc::SIGTERM) }, 0);
        }
        assert_eq!(
            sigterm_handler(),
            libc::SIG_IGN,
            "behind the owner's frame the action is still ignore"
        );
        // SAFETY: raises SIGTERM on this thread, where the action is ignore; the default action would end the process here.
        assert_eq!(unsafe { libc::raise(libc::SIGTERM) }, 0);
    });
}

/// [`served`] for a role with no device beside the port, under a supervisor
/// that panics on containment.
pub(super) fn served_alone(
    mappings: &Mappings,
    lock: &OwnerLock,
    station: (u16, &[(Ipv4Addr, u16)]),
    body: impl for<'b, 'e> FnOnce(Dataplane<'b, 'e, TestPlatform>) -> EnaPort<'e>,
) {
    let supervisor = Arc::new(Unexpected);
    served(
        mappings,
        lock,
        station,
        supervisor,
        &mut (),
        |dataplane, ()| body(dataplane),
    );
}

/// The SPDK driver's configuration on the owner's volume.
pub(super) const SPDK: crate::storage::SpdkConfig = crate::storage::SpdkConfig {
    queue_depth: 10,
    queue_pairs: 1,
    timeout_io_us: 30_000_000,
    timeout_admin_us: 30_000_000,
};

/// The owner's reservation limits on its volume.
pub(super) fn reservations() -> crate::storage::ReservationLimits {
    crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap()
}

/// Device-facing addresses at a backing page's edges: the registration
/// translates a range ending at a page's last byte to that page's address
/// plus the offset, translates the next page from its page-aligned start,
/// and refuses a range crossing between them. The edge is the end of the
/// page that holds a read-response buffer. That pool is carved first and
/// the cases' pools span several pages, so the edge lies inside the arena
/// and its far side has a translation.
fn check_page_edges(registration: &ArenaRegistration<'_>, arena: &BufferArena<TestPlatform>) {
    let page = registration.report().page_size;
    let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    let base = buffer.bytes().as_ptr().addr();
    let edge = (base / page + 1) * page;
    drop(buffer);
    let start = registration
        .iova(edge - page, 1)
        .expect("the page's start translates");
    assert_eq!(
        start % page as u64,
        0,
        "a page's device address is page-aligned"
    );
    assert_eq!(
        registration.iova(edge - 16, 16),
        Some(start + page as u64 - 16),
        "a range ending at the page edge translates within its page"
    );
    let next = registration
        .iova(edge, 16)
        .expect("the next page's start translates");
    assert_eq!(next % page as u64, 0, "the next page starts page-aligned");
    assert!(
        registration.iova(edge - 8, 16).is_none(),
        "a range crossing the page edge refuses"
    );
    eprintln!(
        "native {}, page {page} bytes, edge at {edge:#x}",
        spdk_sys::PINS
    );
}

/// Without traffic, the started port's stop clears and reads back bus
/// mastering, its proof releases the mempools and retires the lease, the
/// registration, the port and the environment then end in order, and the
/// arena's release completes last. The case stops the port itself and
/// leaves the proof with the port for the release, so that it can print
/// how long the stop took and what the function's Transactions Pending
/// read ahead of it.
#[test]
#[ignore = "needs a dataplane ENI bound by kestrike-bind, named by KESTRIKE_MAPPINGS"]
fn the_port_stops_with_proof_and_tears_down_in_order() {
    let (mappings, lock) = mappings();
    served_alone(&mappings, lock, (CLIENT_PORT, &[]), |dataplane| {
        let mut port = dataplane.transport.into_port();
        eprintln!("allowances {:?}", port.allowances());
        for _ in 0..1_000 {
            assert_eq!(port.service(), crate::native::Health::Running);
        }
        let pending = pending_ahead_of_stop(port.bdf());
        let began = Instant::now();
        let stopped = port.stop();
        eprintln!(
            "stop took {:?}; Transactions Pending ahead of it: {pending:?}",
            began.elapsed()
        );
        stopped.expect("the started port's stop is proven");
        port
    });
}

/// What the function at `bdf` shows of its Transactions Pending bit at this
/// instant, for the line a case prints ahead of its port's stop: `None`
/// where the case cannot read it. The read is the case's own, of the
/// function's `config` as the bind module judges its path, and it writes
/// nothing: it walks the capability list to the PCI Express capability and
/// takes the bit of value 0x20 of Device Status, 0x0A bytes into it.
fn pending_ahead_of_stop(bdf: &str) -> Option<bool> {
    let path = crate::bind::Host::system().function_config(bdf).ok()?;
    let config = std::fs::read(path).ok()?;
    if config.get(6)? & 0x10 == 0 {
        return None;
    }
    let mut at = usize::from(config.get(0x34)? & !3);
    // The 48 dwords past the header bound a well-formed list.
    for _ in 0..48 {
        if at < 0x40 {
            return None;
        }
        if *config.get(at)? == 0x10 {
            return Some(config.get(at + 0x0A)? & 0x20 != 0);
        }
        at = usize::from(config.get(at + 1)? & !3);
    }
    None
}

/// The stages a release of a client's start runs where the start failed
/// behind the port's attach and ahead of the view: the caller's stop, the
/// port's stop, the undo, the port's close, the caller's detach, the
/// environment's finish and the arena's release.
const FAILED_BEHIND_ATTACH: [ReleaseStage; 7] = [
    ReleaseStage::CallerStop,
    ReleaseStage::PortStop,
    ReleaseStage::Undo,
    ReleaseStage::PortClose,
    ReleaseStage::CallerDetach,
    ReleaseStage::EnvironmentFinish,
    ReleaseStage::ArenaRelease,
];

/// A client's start of `config` over `mappings` whose body hands the
/// transport back, under a supervisor that panics on containment. The
/// start is over `mappings` with the controller left out where `caller`
/// brings no device, as the shared runner's is, and over `mappings` whole
/// where it brings one. Nothing
/// here shows the function's bus mastering off where the start ends, so a
/// case starts through this only behind [`under_an_iommu`], which starts
/// it only where the host shows the recorded function itself under an
/// IOMMU.
fn started<C: CallerStage<TestPlatform>>(
    config: &DataplaneConfig<'_>,
    mappings: &Mappings,
    mark: MarkKeeper<'_>,
    caller: &mut C,
) -> Ended<(), C::Error> {
    // No case that starts through this polls its port or runs a recovery, so the writer takes no line. A
    // sink would drop the reset log of a case that did.
    let lines =
        Handoff::over(std::io::sink(), "hardware-case-lines", 1, 1).expect("a drain thread");
    let network = Mappings {
        nvme: None,
        ..mappings.clone()
    };
    let inventory = if caller.brings_device() {
        mappings
    } else {
        &network
    };
    bring_up(
        config,
        inventory,
        mark,
        Arc::new(Unexpected),
        &lines,
        TestPlatform::linux(),
        &mut EngineBudget::unlimited(),
        caller,
        |dataplane, _| (Returned::Transport(dataplane.transport), ()),
    )
}

/// A start that fails between the port's attach and its start, on the
/// device: the view's stage refuses a reserve that takes every receive
/// buffer. The start ends with the view's typed error and a release that
/// ran to the arena's, with the port's close in it, and the test process
/// then exits. The port's close runs over queues that were configured and
/// never set up, which the pinned driver's two queue-release functions read
/// without a null test: on a native install without the patch that guards
/// them, this case faults inside the close. The release's report names the
/// port's close as a stage that ran. The port's close returns the failure
/// of the driver's own close, which holds the release at the port's close,
/// so a report that names that stage as ran shows that the driver's close
/// returned zero.
/// The release stops the port where the port attached. Where the port's
/// attach refuses, against this case's design, no port attached, and the
/// release's stop stage clears the bus mastering of the function the
/// environment probed, which the environment's port at its address shows
/// the start to control, with its read-back; the driver's close at an exit
/// through the C library's exit stops nothing. A port's stop that gives no
/// proof asks the case's supervisor, which fails the run; a clear that
/// gives no proof holds the release, and the case fails. Either way its
/// process exits with no proof that the function stopped, and in no-IOMMU mode a
/// process's exit is no proof that a function's DMA stopped. The case
/// therefore starts through [`view_start`], and so only where the host
/// shows the recorded function under an IOMMU. Where the host shows it
/// under none, or the reading cannot be made, the case fails behind its
/// record's read and ahead of the environment's start, with nothing
/// probed, and shows nothing of the release.
#[test]
#[ignore = "needs a dataplane ENI bound by kestrike-bind, named by KESTRIKE_MAPPINGS"]
fn a_start_whose_view_refuses_releases_everything_and_exits_clean() {
    let (mappings, lock) = mappings();
    let Ended { body, release } = view_start(protected(&mappings), |refused| {
        started(refused, &mappings, MarkKeeper::Start(lock), &mut ())
    });
    let error = body.expect_err("the view refuses a reserve of every receive buffer");
    assert_eq!(error, StartError::View(PacketPoolError::Reserve));
    let report = release.unwrap_or_else(|held| panic!("the release held: {held:?}"));
    assert_eq!(report.stages, FAILED_BEHIND_ATTACH);
    eprintln!("observe: failed-start view release {:?}", report.stages);
}

/// A client's stage that reads, behind the registration and ahead of the
/// port's attach, what the driver's probe holds at the function `bdf`: the
/// port's driver and its MAC, or nothing where no port stands there or a
/// read fails. The environment has started by then, so the probe has run,
/// and the port's attach makes the same three reads next.
struct Probed<'m> {
    bdf: &'m str,
    seen: Option<(CString, [u8; 6])>,
}

impl CallerStage<TestPlatform> for Probed<'_> {
    type Error = std::convert::Infallible;

    fn attach(&mut self, _: &mut ArenaRegistration<'_>) -> Result<(), Self::Error> {
        let name = CString::new(self.bdf).expect("a PCI address holds no NUL byte");
        let mut id = 0;
        // SAFETY: `name` is a C string and `id` a valid output.
        if unsafe { spdk_sys::rte_eth_dev_get_port_by_name(name.as_ptr(), &mut id) } != 0 {
            return Ok(());
        }
        let mut info = spdk_sys::rte_eth_dev_info::default();
        let mut mac = spdk_sys::rte_ether_addr::default();
        // SAFETY: `id` names a port, and `info` and `mac` are writable.
        let read = unsafe {
            spdk_sys::rte_eth_dev_info_get(id, &mut info) == 0
                && spdk_sys::rte_eth_macaddr_get(id, &mut mac) == 0
        };
        if read {
            // SAFETY: a successful info call points the driver name at a static string.
            let driver = unsafe { CStr::from_ptr(info.driver_name) };
            self.seen = Some((driver.to_owned(), mac.addr_bytes));
        }
        Ok(())
    }

    fn check(
        &mut self,
        _: &ArenaRegistration<'_>,
        _: &BufferArena<TestPlatform>,
    ) -> Result<(), Self::Error> {
        Ok(())
    }

    fn stop(&mut self) -> Result<Option<DeviceStopped>, Self::Error> {
        Ok(None)
    }

    fn detach(&mut self, _: &Unregistered<'_>) -> Result<(), Self::Error> {
        Ok(())
    }
}

/// A start whose port's attach refuses, on the device: the inventory names
/// a MAC that is not the device's, so the port's qualification refuses it.
/// The case saves the MAC the inventory recorded, changes one bit of it in
/// a copy of the record and starts from the copy. The port gives one error
/// for every identity it refuses, a function with no port and another
/// driver's port among them, so the case also holds a premise: its stage
/// reads, ahead of the port's attach and in this process, the driver and
/// the MAC of the port at the recorded function, and once the start has
/// returned the case requires an ENA port with the saved MAC before it
/// accepts the refusal. So the case shows an ENA port with the saved MAC
/// at the function ahead of the attach and the port's identity error
/// behind it; it does not observe the reads the port makes behind the
/// stage's, and so not which of them the port refused.
/// The start ends with the port's typed error and a complete release, and
/// the test process then exits. The refusal stands ahead of the driver's
/// configure, so the device holds no configured queue: the case passes with
/// the driver's null guards and without them.
/// No port attached, so the release stops no port. Its stop stage clears
/// the bus mastering of the function the environment probed, with its
/// read-back, and the release names that stage: the environment's ENA
/// port at the recorded address shows the start to control the function,
/// whatever MAC the altered record states of it. The driver's close at an
/// exit through the C library's exit frees the function's queues and stops
/// nothing. A clear that gives no proof holds the
/// release, and this case then fails with no proof that the function
/// stopped: its
/// process exits, and in no-IOMMU mode a process's exit is no
/// proof that a function's DMA stopped. The case therefore starts through
/// [`port_attach_start`], and so only where the host shows the recorded
/// function under an IOMMU. Where the host shows it under none, or the
/// reading cannot be made, the case fails behind the read of the host's
/// record and ahead of the environment's start, with nothing probed, and
/// shows nothing of the release.
#[test]
#[ignore = "needs a dataplane ENI bound by kestrike-bind, named by KESTRIKE_MAPPINGS"]
fn a_start_whose_port_attach_refuses_releases_everything_and_exits_clean() {
    let (mut altered, host) = mappings();
    port_attach_start(protected(&altered), |config| {
        let eni = altered.eni.as_mut().expect("the inventory records an ENI");
        let (bdf, recorded) = (eni.eni.bdf.clone(), eni.eni.mac);
        eni.eni.mac[5] ^= 1;
        let base = crate::bind::fixture::temp_base();
        let fixture = crate::scratch::own_dir(&base, "ena-fixture", 0o700);
        altered.write(&fixture.join("mappings")).unwrap();
        let (mappings, _) = locked(&fixture.join("mappings"), || {});
        assert_eq!(mappings, altered, "the altered record reads back");
        let mut caller = Probed {
            bdf: &bdf,
            seen: None,
        };
        let kept = MarkKeeper::Start(host);
        let Ended { body, release } = started(config, &mappings, kept, &mut caller);
        assert_eq!(
            caller.seen,
            Some((c"net_ena".to_owned(), recorded)),
            "ahead of the port's attach, {bdf} is an ENA port with the inventory's MAC; the \
             start ended {body:?}"
        );
        eprintln!(
            "observe: failed-start port-attach premise held: an ENA port with the recorded MAC"
        );
        let error = body.expect_err("the port refuses a MAC that is not its own");
        assert_eq!(
            error,
            StartError::PortAttach(DataplaneError::Port(PortError::Identity))
        );
        let report = release.unwrap_or_else(|held| panic!("the release held: {held:?}"));
        let stages = [
            ReleaseStage::CallerStop,
            ReleaseStage::PortStop,
            ReleaseStage::Undo,
            ReleaseStage::CallerDetach,
            ReleaseStage::EnvironmentFinish,
            ReleaseStage::ArenaRelease,
        ];
        assert_eq!(report.stages, stages);
        std::fs::remove_dir_all(&fixture).unwrap();
        eprintln!(
            "observe: failed-start port-attach release {:?}",
            report.stages
        );
    });
}

/// A client's stage whose check unwinds, and which counts the calls of its
/// stop and of its detach: a release asks the stage for its stop first and
/// for its detach behind the port's close, so both counts at zero show that
/// no release began.
#[derive(Default)]
struct Unwinds {
    stops: u32,
    detaches: u32,
}

impl CallerStage<TestPlatform> for Unwinds {
    type Error = std::convert::Infallible;

    fn attach(&mut self, _: &mut ArenaRegistration<'_>) -> Result<(), Self::Error> {
        Ok(())
    }

    fn check(
        &mut self,
        _: &ArenaRegistration<'_>,
        _: &BufferArena<TestPlatform>,
    ) -> Result<(), Self::Error> {
        panic!("the caller's check unwinds");
    }

    fn stop(&mut self) -> Result<Option<DeviceStopped>, Self::Error> {
        self.stops += 1;
        Ok(None)
    }

    fn detach(&mut self, _: &Unregistered<'_>) -> Result<(), Self::Error> {
        self.detaches += 1;
        Ok(())
    }
}

/// The start of the three failed-start cases, none of whose processes is
/// certain to stop its function ahead of its exit: the case whose caller's
/// check unwinds runs no release, and the release of each of the two
/// others stops the port where it attached and else the function the
/// environment probed, and the case fails where that stop gives no proof:
/// a port's unproven stop asks the case's supervisor, which fails the run,
/// and a clear that gives no proof holds the release.
/// `start` runs with every role's configuration under which a host with no
/// IOMMU is refused, and only where `protected`, the host's reading of the
/// recorded function ([`protected`]), shows it under an IOMMU. The first
/// case's process ends with its
/// function configured and never stopped, and each of the two others',
/// behind such a failure, with no proof that its function stopped, and
/// in no-IOMMU mode a process's exit is no proof that the function's DMA
/// stopped. So where the host shows the function under none, or the
/// reading cannot be made, nothing
/// starts: no environment, and so no probe of the function. The
/// configuration holds the same rule at the arena's registration, which
/// also reads the VFIO mode and stands ahead of the port's attach; the
/// arena of the warm cycle's process-kill rig registers only under an
/// IOMMU for the same reason.
fn under_an_iommu<R>(
    protected: Option<bool>,
    start: impl FnOnce(&DataplaneConfig<'_>) -> R,
) -> Option<R> {
    let config = DataplaneConfig {
        dma: DmaPolicy {
            allow_no_iommu: false,
        },
        ..config(CLIENT_PORT, &[])
    };
    (protected == Some(true)).then(|| start(&config))
}

/// Whether the host shows the recorded network function of `mappings`
/// under an IOMMU, read ahead of the environment's start: the argument of
/// [`under_an_iommu`]. The registration admits the IOMMU posture only
/// where the kernel lists an IOMMU unit, VFIO runs outside its host-wide
/// no-IOMMU mode and the environment's I/O addresses are virtual
/// ([`crate::native::DmaMode`]). That check reads the environment and so
/// stands behind the probe. The gate stands ahead of the probe and reads
/// what makes an exit safe for this one function, by the bind module's
/// reading ([`crate::bind::Host::under_iommu`]): the function stands on
/// `vfio-pci`, the kernel lists an IOMMU unit, and the function's own VFIO
/// group is an IOMMU's. A unit that stands for another device shows
/// nothing of a function in a no-IOMMU group. The gate reads none of the
/// registration's other facts, so a start it admits can still be refused
/// at its registration, behind the probe, as on a host whose VFIO runs in
/// no-IOMMU mode beside this function's IOMMU group.
///
/// # Panics
///
/// Where the record holds no network function.
fn protected(mappings: &Mappings) -> Option<bool> {
    let eni = mappings.eni.as_ref().expect("the inventory records an ENI");
    crate::bind::Host::system().under_iommu(&eni.eni.bdf)
}

/// The unwind case starts nothing where the host shows its function under
/// no IOMMU or the reading cannot be made: the gate returns nothing and
/// its start does not run. Where the host shows the function under one,
/// the start runs once, with a configuration that refuses a host with
/// no IOMMU. A gate that ran its start on a refused host and dropped
/// the result would return nothing there too, so each row counts the
/// start's runs. The port-attach case and the view case start through the
/// same gate, so all three failed-start cases start only where the host
/// shows the recorded function under an IOMMU: none of their processes
/// is certain to stop its function ahead of its exit, and in no-IOMMU mode an
/// exit is no proof that a function's DMA stopped. The refusal is the
/// gate's own: every role's configuration, which the file's other cases
/// start from, admits a host with no IOMMU.
#[test]
fn the_unwind_case_starts_only_under_an_iommu() {
    for protected in [Some(false), None] {
        let mut runs = 0;
        let started = under_an_iommu(protected, |_| runs += 1);
        assert_eq!((started, runs), (None, 0), "{protected:?}: nothing starts");
    }
    let mut runs = 0;
    let admits = under_an_iommu(Some(true), |config| {
        runs += 1;
        config.dma.allow_no_iommu
    });
    assert_eq!(
        (admits, runs),
        (Some(false), 1),
        "the start runs once, under a configuration that refuses a host with no IOMMU"
    );
    assert!(
        config(CLIENT_PORT, &[]).dma.allow_no_iommu,
        "every role's configuration admits a host with no IOMMU, so the refusal is the gate's, \
         which all three failed-start cases start through"
    );
}

/// The start of the case whose port's attach refuses, on a host whose
/// reading of the recorded function is `protected`: `start` runs through
/// [`under_an_iommu`], and where that gate starts nothing the case fails
/// here, with `start` not run.
fn port_attach_start<R>(
    protected: Option<bool>,
    start: impl FnOnce(&DataplaneConfig<'_>) -> R,
) -> R {
    under_an_iommu(protected, start)
        .expect("the port-attach case starts only where the host shows its function under an IOMMU")
}

/// The port-attach case's start runs once where the host shows its
/// function under an IOMMU, with a configuration that refuses a host with
/// no IOMMU. Where the host shows the function under none, or the reading
/// cannot be made, the case fails at its gate and its start does not
/// run. A port-attach case that started from every role's configuration,
/// which admits such a host, or that started on any host, fails here.
#[test]
fn the_port_attach_case_starts_only_under_an_iommu() {
    let mut runs = 0;
    let admits = port_attach_start(Some(true), |config| {
        runs += 1;
        config.dma.allow_no_iommu
    });
    assert_eq!(
        (admits, runs),
        (false, 1),
        "the start runs once, under a configuration that refuses a host with no IOMMU"
    );
    for protected in [Some(false), None] {
        let mut runs = 0;
        let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            port_attach_start(protected, |_| runs += 1);
        }));
        assert!(failed.is_err(), "{protected:?}: the case fails at its gate");
        assert_eq!(runs, 0, "{protected:?}: nothing starts");
    }
}

/// The start of the case whose view refuses, on a host whose reading of
/// the recorded function is `protected`: `start` runs through
/// [`under_an_iommu`], with the gate's configuration and, on it, a reserve
/// of every receive buffer, which the view's stage refuses. Where that
/// gate starts nothing the case fails here, with `start` not run.
fn view_start<R>(protected: Option<bool>, start: impl FnOnce(&DataplaneConfig<'_>) -> R) -> R {
    under_an_iommu(protected, |config| {
        start(&DataplaneConfig {
            reserve: RECEIVE,
            ..*config
        })
    })
    .expect("the view case starts only where the host shows its function under an IOMMU")
}

/// The view case's start runs once where the host shows its function
/// under an IOMMU, with a configuration that refuses a host with no
/// IOMMU and reserves every receive buffer. Where the host shows the
/// function under none, or the reading cannot be made, the case fails
/// at its gate and its start does not run. A view case that started from
/// every role's configuration with its reserve raised, which admits such
/// a host, or that started on any host, fails here.
#[test]
fn the_view_case_starts_only_under_an_iommu() {
    let mut runs = 0;
    let configured = view_start(Some(true), |config| {
        runs += 1;
        (config.dma.allow_no_iommu, config.reserve)
    });
    assert_eq!(
        (configured, runs),
        ((false, RECEIVE), 1),
        "the start runs once, under a configuration that refuses a host with no IOMMU and \
         reserves every receive buffer"
    );
    for protected in [Some(false), None] {
        let mut runs = 0;
        let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            view_start(protected, |_| runs += 1);
        }));
        assert!(failed.is_err(), "{protected:?}: the case fails at its gate");
        assert_eq!(runs, 0, "{protected:?}: nothing starts");
    }
}

/// A start whose caller's check unwinds, on the device: the bring-up runs
/// no release stage, so the port is dropped unclosed with its queues
/// configured and never set up, and the test process then exits with its
/// environment started. The case requires that its stage got neither its
/// stop nor its detach. The storage environment's exit handler closes every
/// bound device through the driver's close, which reads each configured
/// queue's slot. This is the case that reaches the driver's two null guards
/// at the exit: on a native install without them the process faults there,
/// behind this case's own pass line, so the pass line alone is no verdict.
/// The hardware lane and its judge credit the case only where its process
/// ends with status 0, beside one passed test, no other member of its
/// process group left running and the witnesses that the case's entry in
/// the hardware manifest declares.
/// The case starts through [`under_an_iommu`], so it runs to that exit only
/// where the host shows the recorded function under an IOMMU. Where the
/// host shows it under none, or the reading cannot be made, the case fails
/// ahead of the environment's start, with nothing probed, and shows
/// nothing of the exit.
#[test]
#[ignore = "needs a dataplane ENI bound by kestrike-bind, named by KESTRIKE_MAPPINGS"]
fn a_start_whose_callers_check_unwinds_leaves_a_process_that_exits_clean() {
    let (mappings, lock) = mappings();
    let lock = &*lock;
    let mut caller = Unwinds::default();
    let unwound = under_an_iommu(protected(&mappings), |config| {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            started(config, &mappings, MarkKeeper::Caller(lock), &mut caller)
        }))
    })
    .expect("the unwind case starts only where the host shows its function under an IOMMU");
    let panic = unwound.expect_err(
        "the check's panic leaves the call; a start that returns, as one refused at its \
         registration, shows nothing of the exit",
    );
    let text = panic.downcast_ref::<&str>().copied();
    assert_eq!(text, Some("the caller's check unwinds"));
    assert_eq!(
        (caller.stops, caller.detaches),
        (0, 0),
        "an unwound check gets neither the stage's stop nor its detach"
    );
    eprintln!("observe: failed-start caller-check unwound, no release stage ran");
}

/// A client upload core in Ready over two registered source slots of `arena`,
/// its two-fragment object supplied, with the owner's AUTHORITY and READY
/// taken as given, so the DATA path alone is under test.
fn staged_upload<'a>(
    arena: &'a BufferArena<TestPlatform>,
    releases: &'a Releases,
    budget: &mut EngineBudget,
    seed: u64,
) -> (ClientRequests<'a>, UploadCore<'a>, RequestId) {
    let mut requests = ClientRequests::new(RequestTable::new(4, 1, 4), releases, budget).unwrap();
    let object = payload(2 * FRAGMENT_LEN as usize, seed);
    let slots = super::memory::sources(arena, 2, budget).unwrap();
    let (mut core, id) = ready_core(slots, &mut requests, budget, object.len() as u32);
    for (index, fragment) in object.chunks(FRAGMENT_LEN as usize).enumerate() {
        core.supply(&mut requests, id, index as u32, fragment)
            .unwrap();
    }
    (requests, core, id)
}

/// The source-backed DATA frames of one upload, staged through the client's
/// upload core and handed to `burst` as datagrams whose payloads the device
/// reads in place from the registered source slots: the staged slots, in
/// send order, and how many datagrams the transport took. The sources' arena
/// outlives the burst logic's pools, so the upload core's lifetime outlives
/// the transport's.
fn send_data<'a: 'b, 'b, P: Port>(
    core: &mut UploadCore<'a>,
    requests: &mut ClientRequests<'a>,
    burst: &mut Burst<'b, P>,
) -> (Vec<u16>, usize) {
    let crc = Crc32c::detect();
    let mut frames = vec![[0u8; HEADER_LEN]; BATCH];
    let mut staged = Vec::new();
    core.data(requests, BATCH, |epoch, ask, slot, source| {
        // The session fields a live client fills; the owner's part of the handshake is given.
        let header = Header {
            principal: 1,
            key_epoch: 1,
            owner_nonce: [0x0a; 16],
            client_nonce: [0x0c; 16],
            sequence: staged.len() as u64 + 1,
            epoch,
            ..ask
        };
        let frame = &mut frames[staged.len()];
        encode_with_body_crc(crc, &header, [source.bytes(), &[]], source.crc(), frame).unwrap();
        staged.push(slot);
        true
    });
    let slots = core.slots();
    let datagrams: Vec<Outgoing<'_, 'b>> = staged
        .iter()
        .zip(&frames)
        .map(|(&slot, frame)| Outgoing {
            peer: PeerId(0),
            header: frame,
            payload: [
                Payload::Retained(slots[usize::from(slot)].piece().expect("a held slot")),
                Payload::EMPTY,
            ],
        })
        .collect();
    let taken = burst
        .send(&datagrams)
        .expect("the transport takes the batch");
    (staged, taken)
}

/// The census the outstanding witness reads before the first stop call.
#[derive(Debug)]
struct Outstanding {
    /// Header buffers whose device references stand: the sent frames' headers, until a reclaim returns them.
    nic_held: u32,
    /// Receive buffers posted to the ring.
    posted: u32,
    /// The ring's descriptor count.
    rx_ring: u32,
    /// Recoveries the burst logic ran.
    recoveries: u64,
    /// Staged source slots a device reference holds.
    sources_held: usize,
    /// Staged source slots that hand out writable bytes.
    writable: usize,
}

fn outstanding<P: Port>(
    burst: &Burst<'_, P>,
    arena: &BufferArena<TestPlatform>,
    core: &mut UploadCore<'_>,
    staged: &[u16],
) -> Outstanding {
    let (sources_held, writable) = sources(core, staged);
    Outstanding {
        nic_held: arena.report(PoolKind::PacketHeader).nic_held,
        posted: arena.report(PoolKind::PacketReceive).posted,
        rx_ring: burst.rx_ring(),
        recoveries: burst.report().recoveries,
        sources_held,
        writable,
    }
}

/// How many of the `staged` source slots a device reference holds, and how many hand out writable bytes.
fn sources(core: &mut UploadCore<'_>, staged: &[u16]) -> (usize, usize) {
    let slots = core.slots_mut();
    let held = staged
        .iter()
        .filter(|&&slot| slots[usize::from(slot)].device_held())
        .count();
    let writable = staged
        .iter()
        .filter(|&&slot| slots[usize::from(slot)].writable().is_some())
        .count();
    (held, writable)
}

/// The source slots after the device's access ended: every staged slot is
/// free of device references and stays unwritable while its upload holds it;
/// ending the session decides the upload Unknown after its sends and, with
/// the device's references gone, frees its slots, so the bytes become
/// writable; abandon and close then retire the request.
fn check_source_release(
    core: &mut UploadCore<'_>,
    requests: &mut ClientRequests<'_>,
    id: RequestId,
    staged: &[u16],
) {
    assert_eq!(
        sources(core, staged),
        (0, 0),
        "the stop ended the device references and the live upload keeps its source bytes"
    );
    core.end_session(requests, 1);
    assert_eq!(core.outcome(requests, id), Some(UploadOutcome::Unknown));
    assert_eq!(
        sources(core, staged),
        (0, staged.len()),
        "the ended upload's sources are writable once the device's access ended"
    );
    assert!(core.abandon(requests, id));
    assert!(core.close(requests, id), "the abandoned upload retires");
}

/// With accepted source-backed PUT DATA and the receive ring posted, the
/// started port's stop is proven and recorded: before the first stop call
/// the device's references on the sent frames' headers and on the registered
/// source bytes stand, as no reclaim ran since the send, the sources hand
/// out no writable view, the receive ring is fully posted at the driver's
/// `ring - 1` and no recovery ran; the watchdog is armed before the stop;
/// the stop result and the command register's bus-master read-back are
/// recorded; an unproven stop keeps the lease and the source references,
/// whose census the failure records; after the proof every reference is
/// back and the sources free only once their upload ended, the mempools,
/// lease, registration, port and environment then end in order, and the
/// arena's release completes last.
/// The owner's AUTHORITY and READY are taken as given, so the run claims the
/// native access end alone.
#[test]
#[ignore = "needs a dataplane ENI bound by kestrike-bind, named by KESTRIKE_MAPPINGS, and KESTRIKE_PEER"]
fn the_port_stops_with_source_backed_put_data_and_active_rx_outstanding() {
    let (mappings, lock) = mappings();
    let contained = Arc::new(Recorder::new());
    let peers = [(peer(), OWNER_PORT)];
    let supervisor = contained.clone();
    served(
        &mappings,
        lock,
        (CLIENT_PORT, &peers),
        supervisor,
        &mut (),
        |dataplane, ()| stop_with_put_data_outstanding(dataplane, &contained),
    );
}

/// The body of the outstanding-stop case over the started `dataplane`, whose
/// port's supervisor is `contained`: it returns the port stopped, the stop's
/// proof still the port's.
fn stop_with_put_data_outstanding<'e>(
    dataplane: Dataplane<'_, 'e, TestPlatform>,
    contained: &Arc<Recorder>,
) -> EnaPort<'e> {
    let Dataplane {
        transport: mut burst,
        arena,
        pools,
        ..
    } = dataplane;
    let mut budget = EngineBudget::new(1 << 24);
    let releases = Releases::new(4, &mut budget).unwrap();
    let (mut requests, mut core, id) = staged_upload(arena, &releases, &mut budget, 0x5500);
    let (staged, taken) = send_data(&mut core, &mut requests, &mut burst);
    // The count holds a frame the device may hold as well as each frame it accepted; the burst's own word tells the two apart.
    assert!(
        !burst.poisoned(),
        "no post of a DATA frame was uncertain: the burst set no frame aside"
    );
    assert_eq!(
        (staged.len(), taken),
        (2, 2),
        "the transport took both DATA frames and set neither aside, so the device accepted both"
    );
    // The outstanding witness, before the first stop call: no reclaim ran, so the device's references stand.
    let before = outstanding(&burst, arena, &mut core, &staged);
    eprintln!("outstanding before stop: {before:?}");
    assert!(
        before.nic_held > 0,
        "the sent frames' headers are device-held"
    );
    // The driver populates `ring - 1` descriptors at queue start and keeps one open, so head and tail differ while the ring is full.
    assert_eq!(
        before.posted + 1,
        before.rx_ring,
        "the receive ring is fully posted"
    );
    assert_eq!(before.recoveries, 0);
    assert_eq!(
        (before.sources_held, before.writable),
        (staged.len(), 0),
        "the registered source bytes are device-held and hand out no writable view"
    );
    assert_eq!(contained.requests(), 0, "no containment before the stop");
    let watchdog = Watchdog::arm(Duration::from_secs(60), contained.clone()).unwrap();
    let mut port = burst.into_port();
    let pending = pending_ahead_of_stop(port.bdf());
    let began = Instant::now();
    let stopped = watched(port.stop(), &watchdog);
    eprintln!(
        "stop took {:?}; Transactions Pending ahead of it: {pending:?}",
        began.elapsed()
    );
    // The stop's proof stays with the port, for the release to take.
    match stopped {
        Ok(()) => {}
        Err(failure) => {
            let held: Vec<_> = pools.iter().map(|pool| pool.report()).collect();
            let census = (
                arena.report(PoolKind::PacketHeader).nic_held,
                arena.report(PoolKind::PacketReceive).posted,
                sources(&mut core, &staged),
            );
            eprintln!(
                "stop failed ({failure:?}): pool reports {held:?}, header nic_held, receive posted, sources (held, writable) {census:?}"
            );
            drop(watchdog);
            assert!(
                contained.requests() > 0,
                "the failed stop asked for containment"
            );
            if failure == StopFailure::Unproven {
                assert!(
                    port.device_lease().is_some(),
                    "an unproven stop keeps the lease"
                );
                assert_eq!(
                    census.2,
                    (staged.len(), 0),
                    "an unproven stop keeps the source references"
                );
            }
            panic!("the stop failed ({failure:?}); the memory the device may reach stays held");
        }
    }
    let command = port.command().expect("the command register reads back");
    eprintln!("stop proven; command register read-back {command:#06x}");
    assert_eq!(
        command & BUS_MASTER,
        0,
        "the stop certificate reads bus mastering clear"
    );
    drop(watchdog);
    assert_eq!(
        contained.requests(),
        0,
        "the joined watchdog and the port asked for no containment through the stop and its certificate read"
    );
    let after = (
        arena.report(PoolKind::PacketHeader).nic_held,
        arena.report(PoolKind::PacketReceive).posted,
    );
    eprintln!(
        "returns after stop: header nic_held {}, receive posted {}",
        after.0, after.1
    );
    assert_eq!(
        after,
        (0, 0),
        "the stop returned every header and receive buffer"
    );
    check_source_release(&mut core, &mut requests, id, &staged);
    port
}

/// The outstanding-stop schedule over the mock port, which posts `ring - 1`
/// receive buffers at its restart and holds every accepted chain until its
/// stop: the sent headers and the source bytes are device-held and
/// unwritable before the stop with the ring fully posted, the proven stop
/// returns every header and receive buffer, and the sources free only once
/// the upload ended.
#[test]
fn the_outstanding_stop_schedule_holds_sources_over_the_mock_port() {
    let arena = mock::arena();
    let header = mock::arena_pool(arena, PoolKind::PacketHeader, Role::Header);
    let payload_pool = mock::payload_pool(arena, mock::COUNT);
    let receive = mock::arena_pool(arena, PoolKind::PacketReceive, Role::Receive);
    let mut port = MockPort {
        receive: Some(receive.state),
        ..MockPort::open()
    };
    port.start().expect("the mock posts its receive ring");
    let local = Station {
        port: CLIENT_PORT,
        ports: 1,
        ..super::composed_tests::LOCAL
    };
    let peer = Station {
        port: OWNER_PORT,
        ..super::composed_tests::PEER
    };
    let wire = Wire::new(
        local,
        std::slice::from_ref(&peer),
        &mut EngineBudget::unlimited(),
    )
    .unwrap();
    let translation = Box::leak(Box::new(Forged(iova, || true)));
    let mut burst = Burst::new(
        port,
        wire,
        [header.state, payload_pool.state, receive.state],
        translation,
        recovery_watch(),
        BATCH,
        &mut EngineBudget::unlimited(),
    )
    .unwrap();
    let mut budget = EngineBudget::new(1 << 24);
    let releases = Releases::new(4, &mut budget).unwrap();
    let (mut requests, mut core, id) = staged_upload(arena, &releases, &mut budget, 0x5501);
    let (staged, taken) = send_data(&mut core, &mut requests, &mut burst);
    assert_eq!((staged.len(), taken), (2, 2));
    let before = outstanding(&burst, arena, &mut core, &staged);
    assert!(before.nic_held > 0, "{before:?}");
    assert_eq!(before.posted + 1, before.rx_ring, "{before:?}");
    assert_eq!(
        (before.recoveries, before.sources_held, before.writable),
        (0, 2, 0),
        "{before:?}"
    );
    burst.port_mut().stop().expect("the mock proves its stop");
    assert_eq!(
        (
            arena.report(PoolKind::PacketHeader).nic_held,
            arena.report(PoolKind::PacketReceive).posted
        ),
        (0, 0)
    );
    check_source_release(&mut core, &mut requests, id, &staged);
}

/// The owner serves three bodies, one of them many frames, to the client over
/// its ENA port until the serving time passes, completing every GET with no
/// failed frame or unsendable datagram, each datagram from a source port the
/// report counts, then closes, drains, shuts down and tears down
/// in order. A SIGTERM ends the serving early: the test then proves the
/// close, the drain and the teardown, skips the GET count, and prints a line
/// that starts `close requested by SIGTERM`, which the hardware lane reads as
/// a cut-short run that earns no credit.
#[test]
#[ignore = "needs the host pair's dataplane ENIs bound by kestrike-bind, named by KESTRIKE_MAPPINGS"]
fn the_owner_serves() {
    let _term = IgnoredTerm::outside_serving();
    let (mappings, lock) = mappings();
    let seconds: u64 =
        std::env::var("KESTRIKE_SERVE_SECONDS").map_or(300, |text| text.parse().unwrap());
    let peers = [(peer(), CLIENT_PORT)];
    served_alone(&mappings, lock, (OWNER_PORT, &peers), |dataplane| {
        serve_bodies(dataplane, seconds)
    });
}

/// The body of [`the_owner_serves`] over the started `dataplane`: it serves
/// for `seconds`, closes, drains and shuts down, and returns the port.
fn serve_bodies<'e>(dataplane: Dataplane<'_, 'e, TestPlatform>, seconds: u64) -> EnaPort<'e> {
    let Dataplane {
        transport: burst,
        view,
        arena,
        ..
    } = dataplane;
    let storage = heap_storage_on(3 << 20, 512 << 10);
    let mut device = Device::new(&storage, arena);
    for n in 0..BODIES.len() {
        publish(
            &storage,
            &mut device,
            &key(n as u8 + 1),
            METADATA,
            &object(n),
        );
    }
    let Device { volume, control } = device;
    let cache = storage.issue_cache().unwrap();
    let cache_registration = cache.register().unwrap();
    let allowances = burst.port().allowances();
    let mut owner = Owner::start(
        OWNER,
        Bundle {
            cache,
            registration: cache_registration,
            volume,
        },
        Keys {
            principals: &PRINCIPALS[..1],
            entries: &entries()[..1],
            epoch: 1,
            put: &[],
        },
        burst,
        view,
        &mut EngineBudget::new(1 << 26),
    )
    .map_err(|refused| refused.error)
    .unwrap();
    let start = Instant::now();
    let mut serving = Serving::start(Duration::from_secs(seconds));
    while serving.keep() {
        control.tick(64);
        owner.poll(now_us(start));
    }
    // A SIGTERM closes the owner at once, before the clients' rounds finished. The loop's end puts back the
    // action the serving guard found, which is ignore under the case's `IgnoredTerm`, so a signal during the
    // drain or the teardown ends nothing.
    let signalled = serving.signalled();
    drop(serving);
    let closing = Instant::now();
    let _ = owner.close(now_us(start));
    while owner.blockers().is_some() {
        assert!(closing.elapsed() < PATIENCE, "the owner drained");
        control.tick(64);
        owner.poll(now_us(start));
    }
    let (served, report) = (owner.serve_report(), owner.report());
    eprintln!("owner report {report:?} serve report {served:?}");
    assert!(
        signalled || served.completed >= (ROUNDS * BODIES.len()) as u64,
        "every GET completed"
    );
    assert_eq!((report.failed, report.defects), (0, 0));
    let burst = owner.shutdown().map_err(|_| "shut down").unwrap().transport;
    let sent = burst.report();
    eprintln!("burst report {sent:?}");
    assert_eq!(burst.link(), Link::Up);
    assert_eq!(
        (sent.unsendable, sent.quarantined, sent.prepare_refused),
        (0, 0, 0)
    );
    assert!(
        sent.sources.iter().sum::<u64>() >= sent.sent,
        "the report counts a source port for every datagram that left"
    );
    let port = burst.into_port();
    eprintln!(
        "allowances before {allowances:?} after {:?}",
        port.allowances()
    );
    port
}

/// One GET a round completed: its request, the `turn` time after the poll
/// that completed it and the SHA-256 of the bytes it returned.
struct Fetched {
    id: RequestId,
    done_us: u64,
    sha256: [u8; 32],
}

/// `turn` must poll the client once and return monotonic time in
/// microseconds taken after that poll.
fn fetch_round<'m, D: Datagrams<'m>>(
    client: &mut Client<'m, D>,
    round: usize,
    held: &mut Vec<FragmentLease<'m>>,
    turn: &mut impl FnMut(&mut Client<'m, D>) -> u64,
) -> Vec<Fetched> {
    let patience = u64::try_from(PATIENCE.as_micros()).unwrap();
    let mut fetched = Vec::with_capacity(BODIES.len());
    for n in 0..BODIES.len() {
        let begun = turn(client);
        let id = client
            .get(key(n as u8 + 1), 64, 1 << 20, begun, 30_000_000)
            .unwrap();
        let mut bytes = Vec::new();
        loop {
            let now = turn(client);
            assert!(now - begun < patience, "round {round} body {n} finished");
            while let Some(fragment) = client.take(id) {
                assert_eq!(fragment.offset(), bytes.len() as u64, "in order");
                bytes.extend_from_slice(fragment.bytes());
                if round == 0 && fragment.offset() == 0 {
                    held.push(fragment);
                }
            }
            if let Some(outcome) = client.outcome(id) {
                assert_eq!(outcome, Outcome::Complete, "round {round} body {n}");
                fetched.push(Fetched {
                    id,
                    done_us: now,
                    sha256: Sha256::digest(&bytes).into(),
                });
                break;
            }
        }
        assert_eq!(bytes, object(n), "round {round} body {n} is exact");
        while !client.retire(id) {
            turn(client);
        }
    }
    fetched
}

/// The lowercase hex of `bytes`.
pub(super) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn poll_since<'m, D: Datagrams<'m>>(start: Instant) -> impl FnMut(&mut Client<'m, D>) -> u64 {
    move |client| {
        client.poll(now_us(start));
        now_us(start)
    }
}

/// A transport that delays each receive by at least two milliseconds, so a
/// time sampled before a poll and one sampled after it differ.
struct Slow;

impl Datagrams<'_> for Slow {
    fn receive<'p>(
        &mut self,
        _: &'p PacketPool<'p>,
        _: &mut [Option<super::packet::PacketLease<'p>>],
        _: &mut [super::datagram::Received],
    ) -> Result<usize, super::datagram::DatagramError> {
        std::thread::sleep(Duration::from_millis(2));
        Ok(0)
    }

    fn rx_ring(&self) -> u32 {
        0
    }

    fn rx_drawn(&self) -> u64 {
        0
    }

    fn reclaim(&mut self) {}

    fn send(
        &mut self,
        batch: &[Outgoing<'_, '_>],
    ) -> Result<usize, super::datagram::DatagramError> {
        Ok(batch.len())
    }
}

/// The closure [`poll_since`] returns timestamps each turn after polling, so
/// a completion the poll reveals is dated once it was observable.
#[test]
fn a_turn_is_timed_after_its_poll() {
    let pool = super::packet::test_pool(40, 8).unwrap();
    let mut budget = EngineBudget::new(1 << 24);
    let releases = Releases::new(4, &mut budget).unwrap();
    let memory = ClientMemory {
        receive: &pool,
        releases: &releases,
        requests: RequestTable::new(4, 1, 4),
        sources: Box::default(),
        routes: super::client_tests::routes(),
    };
    let keys = [entries()[0]];
    let mut client =
        Client::initialize(client_config(0), memory, Slow, &keys, 1, &mut budget).unwrap();
    let start = Instant::now();
    let mut turn = poll_since(start);
    let before = now_us(start);
    let at = turn(&mut client);
    assert!(
        at >= before + 2_000,
        "the turn time {at} us follows the two millisecond poll begun at or after {before} us"
    );
}

/// Each call is one [`drive`] turn of 100 µs from turn 0.
fn simulated<'m>(
    owner: &mut TestOwner<'_, '_, '_>,
    control: &SimControl,
    nets: &[Rc<RefCell<Net<'_>>>],
) -> impl FnMut(&mut Client<'m, LinkEnd<'m>>) -> u64 {
    let mut at = 0;
    move |client| {
        let now = at * 100;
        at = drive(&mut [client], &mut *owner, control, nets, at, 1, |_| false);
        now
    }
}

fn check_held(held: &[FragmentLease<'_>]) {
    assert_eq!(
        held.len(),
        BODIES.len(),
        "round 0 held each body's first fragment"
    );
    for (n, lease) in held.iter().enumerate() {
        let body = object(n);
        assert_eq!(
            lease.bytes(),
            &body[..lease.bytes().len()],
            "a held first-round lease is unchanged"
        );
    }
}

/// Resets the client's port, requires an in-place recovery with the link up,
/// the low-latency placement unchanged and a recorded pause, then runs
/// `round` and requires its first GET to complete with exact bytes within
/// `bound` of the end of the reset turns, printing the reset and that GET as the reset
/// profile's conjunction reads them.
fn reset_then_fetch<'m, 'e>(
    client: &mut Client<'m, Burst<'m, EnaPort<'e>>>,
    round: usize,
    held: &mut Vec<FragmentLease<'m>>,
    turn: &mut impl FnMut(&mut Client<'m, Burst<'m, EnaPort<'e>>>) -> u64,
    bound: Duration,
) {
    let llq = client.transport().port().report().llq;
    // Service reads the flag on one of these `CAUSE_TURNS` turns.
    client.transport().port().request_reset();
    let mut recovered_us = 0;
    for _ in 0..CAUSE_TURNS {
        recovered_us = turn(client);
    }
    let report = client.transport().report();
    assert_eq!(
        (client.transport().link(), report.resets, report.recoveries),
        (Link::Up, 1, 1),
        "the reset recovered in place"
    );
    assert_eq!(client.transport().port().report().llq, llq);
    assert!(report.pause_us > 0, "the recovery recorded its pause");
    eprintln!(
        "observe: reset {} recovered link up llq unchanged pause {} us",
        report.resets, report.pause_us
    );
    let first = fetch_round(client, round, held, turn).remove(0);
    let after_us = first.done_us - recovered_us;
    assert!(
        u128::from(after_us) <= bound.as_micros(),
        "the post-reset GET completed in {after_us} us, past its {bound:?} bound"
    );
    eprintln!(
        "observe: post-reset-get after reset {} sha256 {} outcome complete within {} ms request {:?} after {after_us} us",
        report.resets,
        hex(&first.sha256),
        bound.as_millis(),
        first.id
    );
}

/// The client fetches every body for its rounds, holding each body's first
/// fragment from round 0. Under `KESTRIKE_ALLOW_RESET=1` it resets its
/// port halfway: the reset must recover in place with the link up and the
/// low-latency placement unchanged, printing `observe: reset N recovered`
/// with the pause, and the round's first GET must then return exact bytes
/// within the `KESTRIKE_POST_RESET_GET_MS` bound, printing `observe:
/// post-reset-get after reset N` with its request, bytes digest and outcome,
/// so the reset profile's conjunction binds the reset and the GET to one
/// episode.
#[test]
#[ignore = "needs the host pair's dataplane ENIs bound by kestrike-bind, named by KESTRIKE_MAPPINGS"]
fn the_client_fetches() {
    let reset_round = std::env::var("KESTRIKE_ALLOW_RESET").as_deref() == Ok("1");
    let post_reset_bound = reset_round.then(|| {
        Duration::from_millis(
            std::env::var("KESTRIKE_POST_RESET_GET_MS")
                .expect("a reset round needs KESTRIKE_POST_RESET_GET_MS, the post-reset GET bound")
                .parse()
                .expect("the post-reset GET bound is a whole number of milliseconds"),
        )
    });
    let (mappings, lock) = mappings();
    let peers = [(peer(), OWNER_PORT)];
    served_alone(&mappings, lock, (CLIENT_PORT, &peers), |dataplane| {
        fetch_rounds(dataplane, post_reset_bound)
    });
}

/// The body of [`the_client_fetches`] over the started `dataplane`: the
/// session, the rounds, with the reset round where `post_reset_bound` gives
/// its bound, and the close; it returns the port.
fn fetch_rounds<'e>(
    dataplane: Dataplane<'_, 'e, TestPlatform>,
    post_reset_bound: Option<Duration>,
) -> EnaPort<'e> {
    let Dataplane {
        transport: burst,
        view,
        ..
    } = dataplane;
    let allowances = burst.port().allowances();
    let mut budget = EngineBudget::new(1 << 24);
    let releases = Releases::new(4, &mut budget).unwrap();
    let memory = ClientMemory {
        receive: view,
        releases: &releases,
        requests: RequestTable::new(4, 1, 4),
        sources: Box::default(),
        routes: super::client_tests::routes(),
    };
    let keys = [entries()[0]];
    let mut client =
        Client::initialize(client_config(0), memory, burst, &keys, 1, &mut budget).unwrap();
    let start = Instant::now();
    client.session(now_us(start));
    while client.state() != SessionState::Active {
        assert!(start.elapsed() < PATIENCE, "the session opened");
        client.poll(now_us(start));
    }
    let mut turn = poll_since(start);
    let mut held = Vec::new();
    for round in 0..ROUNDS {
        if round == ROUNDS / 2
            && let Some(bound) = post_reset_bound
        {
            reset_then_fetch(&mut client, round, &mut held, &mut turn, bound);
        } else {
            fetch_round(&mut client, round, &mut held, &mut turn);
        }
    }
    check_held(&held);
    drop((held, turn));
    let (report, burst) = client.close(now_us(start));
    assert!(!report.blocked);
    // A close frame that met an uncertain post counts as taken and leaves the report unblocked; the burst's own word tells such a post from a frame the device accepted.
    assert!(
        !burst.poisoned(),
        "no post of the close was uncertain: the burst set no frame aside"
    );
    let sent = burst.report();
    eprintln!("burst report {sent:?}");
    assert_eq!(burst.link(), Link::Up);
    assert!(
        sent.sources.iter().sum::<u64>() >= sent.sent,
        "the report counts a source port for every datagram that left"
    );
    assert_eq!(sent.recoveries, u64::from(post_reset_bound.is_some()));
    let port = burst.into_port();
    eprintln!(
        "allowances before {allowances:?} after {:?}",
        port.allowances()
    );
    port
}

/// The reset profile's conjunction names the digest of the bytes the
/// post-reset GET must return, the first body's object, so the judge holds
/// the GET to those exact bytes after reset 1 within the declared bound.
#[test]
fn the_reset_profile_names_the_digest_of_the_first_body() {
    let manifest = include_str!("../../../../scripts/hardware-profiles.json");
    let entry = format!(
        "\"client:post-reset-get after reset 1 sha256 {} outcome complete within {{KESTRIKE_POST_RESET_GET_MS}} ms request \"",
        hex(&Sha256::digest(object(0)))
    );
    assert!(manifest.contains(&entry), "the reset profile names {entry}");
}

#[test]
fn the_client_rounds_complete_against_an_in_memory_owner() {
    let storage = heap_storage_on(3 << 20, 512 << 10);
    let buffers = arena_on(TestPlatform::heap(4096), 8, 5);
    let receive = owner_pool();
    let client_pool = owner_pool();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let (client_end, owner_end, net) = network(64, 8384, 1, [Faults::default(); 2]);
    let objects: Vec<Vec<u8>> = (0..BODIES.len()).map(object).collect();
    let published: Vec<([u8; 32], usize, &[u8])> = objects
        .iter()
        .enumerate()
        .map(|(n, body)| (key(n as u8 + 1), METADATA, body.as_slice()))
        .collect();
    let (mut owner, control) = start(&storage, &buffers, &receive, &published, vec![owner_end]);
    let mut client = client(0, &client_pool, &releases, client_end);
    let nets = [net];
    let mut turn = simulated(&mut owner, &control, &nets);
    client.session(0);
    while client.state() != SessionState::Active {
        assert!(turn(&mut client) < 1_000_000, "the session opened");
    }
    let mut held = Vec::new();
    for round in 0..ROUNDS {
        fetch_round(&mut client, round, &mut held, &mut turn);
    }
    check_held(&held);
}

/// In-place recovery on the device through the burst logic: a reset event
/// stops admission, the stop is proven, the registration rechecked, the
/// function reset, the driver re-initialized with the same low-latency
/// placement, and the port restarted, with its pause recorded; service then
/// stays running and the ordered teardown follows. It resets the device, so
/// it runs only under `KESTRIKE_ALLOW_RESET=1`; the client test's reset
/// round proves frames flow after recovery.
#[test]
#[ignore = "resets the dataplane ENI; needs KESTRIKE_ALLOW_RESET=1, KESTRIKE_MAPPINGS and KESTRIKE_PEER"]
fn the_port_recovers_in_place() {
    assert_eq!(
        std::env::var("KESTRIKE_ALLOW_RESET").as_deref(),
        Ok("1"),
        "a device reset needs separate approval"
    );
    let (mappings, lock) = mappings();
    let peers = [(peer(), OWNER_PORT)];
    served_alone(&mappings, lock, (CLIENT_PORT, &peers), |dataplane| {
        recover_in_place(dataplane.transport)
    });
}

/// The body of [`the_port_recovers_in_place`] over the started transport: it returns the port.
fn recover_in_place<'e>(mut burst: Burst<'_, EnaPort<'e>>) -> EnaPort<'e> {
    let before = burst.port().report();
    burst.port().request_reset();
    crate::net::Datagrams::reclaim(&mut burst);
    let report = burst.report();
    eprintln!("recovery pause {} us", report.pause_us);
    assert_eq!(
        (burst.link(), report.resets, report.recoveries),
        (Link::Up, 1, 1)
    );
    assert_eq!(
        (
            report.episode.reached,
            report.episode.expired_at,
            report.episode.containment_requested
        ),
        (Some(RecoveryStage::Restart), None, false),
        "every stage ran under the watchdog, which the episode disarmed"
    );
    // The restart re-probes and requires the attach-time placement; a recovery counts only when it matched.
    assert_eq!(burst.port().report().llq, before.llq);
    for _ in 0..1_000 {
        crate::net::Datagrams::reclaim(&mut burst);
    }
    assert_eq!(
        burst.report().resets,
        1,
        "service stays running after the restart"
    );
    burst.into_port()
}

/// Datagrams in one paced burst.
const HOLD_BATCH: usize = 16;
/// Sources the card case sends from, which bounds the references out at once.
const HOLD_IN_FLIGHT: usize = 32;
/// Lone datagrams sent per payload size and reclaim period.
const HOLD_LONE: usize = 20_000;
/// Bursts sent per paced shape and reclaim period.
const HOLD_BURSTS: usize = 5_000;
/// Nanoseconds a shape waits after its last send or return while a reference is out.
const HOLD_PATIENCE_NS: u64 = 1_000_000_000;
/// Nanoseconds between reclaims in the card case: zero runs them back to back, and 20,000 and 60,000 run one each turn.
const HOLD_TURNS_NS: [u64; 3] = [0, 20_000, 60_000];

/// When a shape sends its next burst.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pace {
    /// After the device returned the source reference of every datagram the shape sent before.
    Drained,
    /// The shape schedules bursts at multiples of the interval in nanoseconds from its start. It sends an overdue burst at the next reclaim.
    Every(u64),
}

/// A `turn_ns` of zero runs reclaims back to back. While a reference is outstanding, the shape ends `patience_ns` after its last send or return.
#[derive(Debug, Clone, Copy)]
struct Shape {
    payload_len: usize,
    /// Datagrams in one burst, from 1 to [`HOLD_BATCH`].
    batch: usize,
    bursts: usize,
    pace: Pace,
    turn_ns: u64,
    patience_ns: u64,
}

/// Each time is in nanoseconds of the shape's clock.
#[derive(Debug, Default)]
struct Reading {
    /// One time per returned reference: from the clock read before the datagram's send call to the clock read after the first reclaim that left its source with no device reference.
    holds: Vec<u64>,
    /// One time per send call that took a datagram: from the clock read before the call to the clock read after it.
    posts: Vec<u64>,
    taken: u64,
    /// Datagrams the transport left with the caller.
    untaken: u64,
    /// Bursts skipped because fewer sources than the batch were free of device references.
    skipped: u64,
    /// `unreturned` counts sources with outstanding device references when `patience_ns` expires. Only returned references contribute samples to `holds`.
    unreturned: usize,
    /// The send error that ended the shape's sends.
    refused: Option<DatagramError>,
    reclaims: u64,
    elapsed_ns: u64,
}

/// `device` receives the number of completed reclaims before each `burst.reclaim()`. `hold_times` samples hold durations after reclaim and reuses a sent source only after its device reference returns. Skipped bursts count toward `shape.bursts`. The loop ends when all scheduled bursts have been counted and all references have returned, or when a reference remains outstanding and the time since the last send or return exceeds `shape.patience_ns`.
///
/// # Panics
///
/// `hold_times` panics if `shape.batch` falls outside `1..=HOLD_BATCH.min(sources.len())` or if `shape.payload_len` exceeds the length of a source selected for a send.
fn hold_times<'a, P: Port>(
    burst: &mut Burst<'a, P>,
    sources: &[Buffer<'a>],
    shape: Shape,
    clock: &mut impl FnMut() -> u64,
    mut device: impl FnMut(&mut Burst<'a, P>, u64),
) -> Reading {
    assert!((1..=HOLD_BATCH.min(sources.len())).contains(&shape.batch));
    let header = [0x22; HEADER_LEN];
    let mut sent: Vec<Option<u64>> = vec![None; sources.len()];
    let mut datagrams: Vec<Outgoing<'_, 'a>> = Vec::with_capacity(shape.batch);
    let mut picked = [0; HOLD_BATCH];
    let samples = shape.batch.saturating_mul(shape.bursts);
    let mut reading = Reading {
        holds: Vec::with_capacity(samples),
        posts: Vec::with_capacity(samples),
        ..Reading::default()
    };
    let start = clock();
    let (mut last, mut next_turn) = (start, start);
    let (mut out, mut bursts) = (0usize, 0usize);
    loop {
        device(burst, reading.reclaims);
        burst.reclaim();
        reading.reclaims += 1;
        let now = clock();
        for (ahead, source) in sent.iter_mut().zip(sources) {
            if let Some(at) = *ahead
                && !source.device_held()
            {
                reading.holds.push(now.saturating_sub(at));
                *ahead = None;
                out -= 1;
                last = now;
            }
        }
        reading.elapsed_ns = now.saturating_sub(start);
        if bursts == shape.bursts && out == 0 {
            break;
        }
        if out > 0 && now.saturating_sub(last) > shape.patience_ns {
            reading.unreturned = out;
            break;
        }
        let due = match shape.pace {
            Pace::Drained => out == 0,
            Pace::Every(gap) => now.saturating_sub(start) >= gap.saturating_mul(bursts as u64),
        };
        if bursts < shape.bursts && due {
            bursts += 1;
            let mut free = 0;
            for (index, (ahead, source)) in sent.iter().zip(sources).enumerate() {
                if free < shape.batch && ahead.is_none() && !source.device_held() {
                    picked[free] = index;
                    free += 1;
                }
            }
            if free < shape.batch {
                reading.skipped += 1;
            } else {
                datagrams.clear();
                datagrams.extend(picked[..shape.batch].iter().map(|&index| {
                    let range = sources[index].source(0..shape.payload_len);
                    Outgoing {
                        peer: PeerId(0),
                        header: &header,
                        payload: [
                            Payload::Retained(range.expect("the payload lies inside its source")),
                            Payload::EMPTY,
                        ],
                    }
                }));
                let mut offered = 0;
                while offered < shape.batch {
                    let ahead = clock();
                    let taken = burst.send(&datagrams[offered..]);
                    let behind = clock();
                    match taken {
                        Ok(taken) if taken > 0 => {
                            let taken = taken.min(shape.batch - offered);
                            reading.posts.push(behind.saturating_sub(ahead));
                            for &index in &picked[offered..offered + taken] {
                                sent[index] = Some(ahead);
                            }
                            offered += taken;
                            out += taken;
                            reading.taken += taken as u64;
                            last = behind;
                        }
                        Ok(_) => break,
                        Err(error) => {
                            reading.refused = Some(error);
                            bursts = shape.bursts;
                            break;
                        }
                    }
                }
                reading.untaken += (shape.batch - offered) as u64;
            }
        }
        if shape.turn_ns > 0 {
            next_turn = next_turn.saturating_add(shape.turn_ns);
            let mut at = clock();
            while at < next_turn {
                std::hint::spin_loop();
                at = clock();
            }
            next_turn = at;
        }
    }
    reading
}

/// Nearest-rank order statistics: the percentile of `q` per mille is the sample at rank `ceil(count * q / 1000)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Spread {
    count: usize,
    p50: u64,
    p90: u64,
    p99: u64,
    p999: u64,
    max: u64,
}

/// Sorts `samples` and returns their [`Spread`], or `None` for an empty slice.
fn spread(samples: &mut [u64]) -> Option<Spread> {
    samples.sort_unstable();
    let max = *samples.last()?;
    let at = |per_mille: u128| {
        let rank = (samples.len() as u128 * per_mille).div_ceil(1000);
        samples[rank as usize - 1]
    };
    Some(Spread {
        count: samples.len(),
        p50: at(500),
        p90: at(900),
        p99: at(990),
        p999: at(999),
        max,
    })
}

/// `pace_gap_ns` rounds the burst interval up to whole nanoseconds at `rate_bps * tenths / 10` bits per second. Each of the `batch` datagrams contributes `payload_len + HEADER_LEN + FRAME_OVERHEAD` bytes. The function returns `None` for a zero rate, `u128` intermediate overflow, or an interval above `u64::MAX`.
fn pace_gap_ns(rate_bps: u64, tenths: u64, batch: usize, payload_len: usize) -> Option<u64> {
    let bytes = (FRAME_OVERHEAD as u128 + HEADER_LEN as u128).checked_add(payload_len as u128)?;
    let bits = bytes.checked_mul(batch as u128)?.checked_mul(8)?;
    let carried = u128::from(rate_bps) * u128::from(tenths);
    if carried == 0 {
        return None;
    }
    u64::try_from(bits.checked_mul(10_000_000_000)?.div_ceil(carried)).ok()
}

/// `hold_rate` accepts strings of ASCII decimal digits whose value is in `1..=u64::MAX`.
fn hold_rate(text: Option<&str>) -> Option<u64> {
    let text = text?;
    let digits = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    let rate = digits.then(|| text.parse::<u64>().ok()).flatten()?;
    (rate > 0).then_some(rate)
}

/// `hold_shapes` uses drained single datagrams with payload lengths of 1,000 and `FRAGMENT_LEN` bytes, then batches of `HOLD_BATCH` datagrams with `FRAGMENT_LEN`-byte payloads at 50% and 90% of `rate_bps`. It returns `None` if either `pace_gap_ns` call returns `None`.
fn hold_shapes(rate_bps: u64, turn_ns: u64) -> Option<[Shape; 4]> {
    let fragment = FRAGMENT_LEN as usize;
    let lone = |payload_len| Shape {
        payload_len,
        batch: 1,
        bursts: HOLD_LONE,
        pace: Pace::Drained,
        turn_ns,
        patience_ns: HOLD_PATIENCE_NS,
    };
    let paced = |tenths| {
        Some(Shape {
            payload_len: fragment,
            batch: HOLD_BATCH,
            bursts: HOLD_BURSTS,
            pace: Pace::Every(pace_gap_ns(rate_bps, tenths, HOLD_BATCH, fragment)?),
            turn_ns,
            patience_ns: HOLD_PATIENCE_NS,
        })
    };
    Some([lone(1_000), lone(fragment), paced(5)?, paced(9)?])
}

fn hold_line(shape: &Shape, reading: &mut Reading) -> String {
    let figures = |samples: &mut [u64]| match spread(samples) {
        Some(s) => format!(
            "count {} p50 {} p90 {} p99 {} p99.9 {} max {}",
            s.count, s.p50, s.p90, s.p99, s.p999, s.max
        ),
        None => "count 0".to_owned(),
    };
    let (holds, posts) = (figures(&mut reading.holds), figures(&mut reading.posts));
    format!(
        "hold-time payload {} batch {} bursts {} pace {:?} turn_ns {}: hold_ns {holds}; send_call_ns {posts}; taken {} untaken {} skipped {} unreturned {} refused {:?} reclaims {} elapsed_ns {}",
        shape.payload_len,
        shape.batch,
        shape.bursts,
        shape.pace,
        shape.turn_ns,
        reading.taken,
        reading.untaken,
        reading.skipped,
        reading.unreturned,
        reading.refused,
        reading.reclaims,
        reading.elapsed_ns
    )
}

/// For each reclaim period in [`HOLD_TURNS_NS`] and each shape from [`hold_shapes`], the test prints one `observe: hold-time` line: the count, p50, p90, p99, p99.9 and greatest of the hold times and of the send calls in nanoseconds, then the shape's counts, the port's allowance counts and the payload pool's ops report before and after the shape. The test passes only if every send succeeds, the device returns every accepted datagram's source reference, and `resets`, `quarantined`, and `stray` remain unchanged across each shape.
#[test]
#[ignore = "needs a dataplane ENI bound by kestrike-bind, named by KESTRIKE_MAPPINGS, KESTRIKE_PEER and KESTRIKE_HOLD_RATE_BPS"]
fn the_port_returns_every_sent_source_and_its_hold_times_are_read() {
    let rate = std::env::var("KESTRIKE_HOLD_RATE_BPS").ok();
    let rate = hold_rate(rate.as_deref())
        .expect("set KESTRIKE_HOLD_RATE_BPS to the port's allowance in bits a second");
    let shapes = HOLD_TURNS_NS
        .map(|turn_ns| hold_shapes(rate, turn_ns).expect("the rate gives each paced shape a gap"));
    let (mappings, lock) = mappings();
    let peers = [(peer(), OWNER_PORT)];
    served_alone(&mappings, lock, (CLIENT_PORT, &peers), |dataplane| {
        read_hold_times(dataplane, shapes.as_flattened())
    });
}

fn read_hold_times<'e>(
    dataplane: Dataplane<'_, 'e, TestPlatform>,
    shapes: &[Shape],
) -> EnaPort<'e> {
    let Dataplane {
        transport: mut burst,
        arena,
        pools,
        ..
    } = dataplane;
    let free = arena.report(PoolKind::ReadResponse).free as usize;
    let sources: Vec<Buffer<'_>> = (0..free.min(HOLD_IN_FLIGHT))
        .map(|n| {
            let mut source = arena
                .acquire(PoolKind::ReadResponse)
                .expect("the report counted this buffer free");
            source.bytes_mut().fill(n as u8);
            source
        })
        .collect();
    assert!(
        sources.len() >= HOLD_BATCH,
        "{} read-response buffers are free where a burst needs {HOLD_BATCH}",
        sources.len()
    );
    let began = Instant::now();
    let mut clock = || u64::try_from(began.elapsed().as_nanos()).unwrap_or(u64::MAX);
    let status = std::fs::read_to_string("/proc/thread-self/status").unwrap_or_default();
    let cpus = status
        .lines()
        .find(|line| line.starts_with("Cpus_allowed_list:"))
        .unwrap_or("Cpus_allowed_list: unread");
    eprintln!("observe: hold-time thread {cpus}");
    for &shape in shapes {
        let before = (burst.report(), burst.port().counts(), pools[1].report());
        let mut reading = hold_times(&mut burst, &sources, shape, &mut clock, |_, _| {});
        let after = (burst.report(), burst.port().counts(), pools[1].report());
        eprintln!(
            "observe: {}; sources {}; allowance counts {:?} to {:?}; payload ops {:?} to {:?}",
            hold_line(&shape, &mut reading),
            sources.len(),
            before.1.allowances,
            after.1.allowances,
            before.2,
            after.2
        );
        assert_eq!(reading.refused, None, "a send failed");
        assert_eq!(
            (after.0.resets, after.0.quarantined, after.2.stray),
            (before.0.resets, before.0.quarantined, before.2.stray),
            "a recovery, an uncertain post or a stray descriptor voids the shape's times"
        );
        assert_eq!(
            (reading.unreturned, reading.holds.len() as u64),
            (0, reading.taken),
            "the device returned the reference of every datagram it took"
        );
    }
    drop(sources);
    burst.into_port()
}

fn hold_fixture() -> (
    Burst<'static, MockPort>,
    Vec<Buffer<'static>>,
    mock::MockPool,
) {
    let count = HOLD_IN_FLIGHT as u32;
    let arena = mock::arena_sized([count, 8, 2 * count]);
    let header = mock::arena_pool(arena, PoolKind::PacketHeader, Role::Header);
    let payload = mock::payload_pool(arena, 2 * count);
    let receive = mock::arena_pool(arena, PoolKind::PacketReceive, Role::Receive);
    let local = Station {
        port: CLIENT_PORT,
        ports: 1,
        ..super::composed_tests::LOCAL
    };
    let peers: &'static [Station] = Box::leak(Box::new([Station {
        port: OWNER_PORT,
        ..super::composed_tests::PEER
    }]));
    let wire = Wire::new(local, peers, &mut EngineBudget::unlimited()).unwrap();
    let translation = Box::leak(Box::new(Forged(iova, || true)));
    let burst = Burst::new(
        MockPort::open(),
        wire,
        [header.state, payload.state, receive.state],
        translation,
        recovery_watch(),
        BATCH,
        &mut EngineBudget::unlimited(),
    )
    .unwrap();
    let sources = (0..count)
        .map(|n| {
            let mut source = arena.acquire(PoolKind::ReadResponse).unwrap();
            source.bytes_mut().fill(n as u8);
            source
        })
        .collect();
    (burst, sources, payload)
}

fn stepping_clock() -> impl FnMut() -> u64 {
    let mut now = 0;
    move || {
        now += 1_000;
        now
    }
}

/// `hold_times` records each source's hold time on the first reclaim that returns its payload descriptor, even when the header returns earlier or another chain returns first. The payload pool counts the duplicate descriptor as `stray`. The third source remains device-held past `patience_ns`, so the next run with the same sources skips its burst.
#[test]
fn the_hold_reading_books_a_late_a_doubled_and_a_missing_return_over_the_mock_port() {
    let (mut burst, sources, payload) = hold_fixture();
    let shape = Shape {
        payload_len: 1_000,
        batch: 3,
        bursts: 1,
        pace: Pace::Drained,
        turn_ns: 0,
        patience_ns: 20_000,
    };
    let mut clock = stepping_clock();
    let script = |burst: &mut Burst<'static, MockPort>, reclaims: u64| {
        let port = burst.port_mut();
        port.take_accepted();
        match reclaims {
            1 => {
                port.return_apart(1);
                let descriptor = port.segment_returns[1];
                port.segment_returns.push(descriptor);
            }
            4 => port.cleanup = (0, 1),
            _ => port.cleanup = (0, 0),
        }
    };
    let reading = hold_times(&mut burst, &sources[..3], shape, &mut clock, script);
    assert_eq!(reading.holds, [3_000, 5_000]);
    assert_eq!(reading.posts, [1_000]);
    assert_eq!((reading.taken, reading.untaken, reading.skipped), (3, 0, 0));
    assert_eq!(
        (reading.unreturned, reading.refused, reading.elapsed_ns),
        (1, None, 28_000),
        "the shape ended at the first read more than 20,000 ns behind the last return at 8,000 ns"
    );
    assert_eq!(payload.state.report().stray, 1);
    assert_eq!(
        [0, 1, 2].map(|n| sources[n].device_held()),
        [false, false, true]
    );
    let again = hold_times(&mut burst, &sources[..3], shape, &mut clock, |burst, _| {
        burst.port_mut().take_accepted();
    });
    assert_eq!(
        (
            again.taken,
            again.skipped,
            again.holds.len(),
            again.unreturned
        ),
        (0, 1, 0, 0)
    );
    burst.port_mut().stop().expect("the mock proves its stop");
    assert!(!sources[2].device_held());
}

/// With 1,000 ns clock steps, `Pace::Drained` starts each send on an empty port. The interval from the pre-send read to the post-reclaim read is 2,000 ns. With 20,000 ns turns, `Pace::Every(100_000)` sends at the first reclaim at or after each deadline. Both `BATCH` calls share the next reclaim, giving the first call a 19,000 ns hold and the second a 17,000 ns hold.
#[test]
fn the_hold_shapes_read_exact_times_under_a_stepping_clock_over_the_mock_port() {
    let (mut burst, sources, _payload) = hold_fixture();
    burst.port_mut().cleanup = (0, usize::MAX);
    let drain = |burst: &mut Burst<'static, MockPort>, _| {
        let port = burst.port_mut();
        port.take_accepted();
        assert!(port.held.len() <= HOLD_BATCH, "{}", port.held.len());
    };
    let lone = Shape {
        payload_len: 1_000,
        batch: 1,
        bursts: 5,
        pace: Pace::Drained,
        turn_ns: 0,
        patience_ns: HOLD_PATIENCE_NS,
    };
    let mut reading = hold_times(&mut burst, &sources, lone, &mut stepping_clock(), drain);
    assert_eq!(reading.holds, [2_000; 5]);
    assert_eq!(reading.posts, [1_000; 5]);
    assert_eq!(
        (reading.taken, reading.reclaims, reading.elapsed_ns),
        (5, 6, 16_000)
    );
    assert_eq!((burst.port().bursts, burst.port().burst_len), (5, 1));
    assert_eq!(
        hold_line(&lone, &mut reading),
        "hold-time payload 1000 batch 1 bursts 5 pace Drained turn_ns 0: hold_ns count 5 p50 2000 p90 2000 p99 2000 p99.9 2000 max 2000; send_call_ns count 5 p50 1000 p90 1000 p99 1000 p99.9 1000 max 1000; taken 5 untaken 0 skipped 0 unreturned 0 refused None reclaims 6 elapsed_ns 16000"
    );
    let paced = Shape {
        payload_len: FRAGMENT_LEN as usize,
        batch: HOLD_BATCH,
        bursts: 3,
        pace: Pace::Every(100_000),
        turn_ns: 20_000,
        patience_ns: HOLD_PATIENCE_NS,
    };
    let mut reading = hold_times(&mut burst, &sources, paced, &mut stepping_clock(), drain);
    assert_eq!(reading.posts, [1_000; 6]);
    assert_eq!(
        (reading.taken, reading.skipped, reading.unreturned),
        (48, 0, 0)
    );
    assert_eq!((reading.reclaims, reading.elapsed_ns), (12, 221_000));
    let figures = spread(&mut reading.holds).unwrap();
    assert_eq!(reading.holds[..24], [17_000; 24]);
    assert_eq!(reading.holds[24..], [19_000; 24]);
    assert_eq!(
        figures,
        Spread {
            count: 48,
            p50: 17_000,
            p90: 19_000,
            p99: 19_000,
            p999: 19_000,
            max: 19_000
        }
    );
}

/// `spread` uses nearest-rank percentiles. `pace_gap_ns` rounds fractional nanoseconds up to keep each shape at or below its share of the rate.
#[test]
fn the_hold_figures_take_nearest_ranks_and_the_paced_gaps_round_up() {
    assert_eq!(spread(&mut []), None);
    let few = spread(&mut [5, 1, 4, 2, 3]).unwrap();
    assert_eq!(
        (few.count, few.p50, few.p90, few.p99, few.p999, few.max),
        (5, 3, 5, 5, 5, 5)
    );
    let mut thousand: Vec<u64> = (1..=1_000).rev().collect();
    let many = spread(&mut thousand).unwrap();
    assert_eq!(
        (
            many.count, many.p50, many.p90, many.p99, many.p999, many.max
        ),
        (1_000, 500, 900, 990, 999, 1_000)
    );
    let fragment = FRAGMENT_LEN as usize;
    assert_eq!(
        (FRAME_OVERHEAD + HEADER_LEN + fragment) * HOLD_BATCH * 8,
        1_078_528
    );
    let rate = 10_785_280_000;
    assert_eq!(pace_gap_ns(rate, 5, HOLD_BATCH, fragment), Some(200_000));
    assert_eq!(pace_gap_ns(rate, 9, HOLD_BATCH, fragment), Some(111_112));
    assert_eq!(pace_gap_ns(0, 5, HOLD_BATCH, fragment), None);
    assert_eq!(pace_gap_ns(rate, 0, HOLD_BATCH, fragment), None);
    assert_eq!(pace_gap_ns(1, 1, usize::MAX, usize::MAX), None);
    let shapes = hold_shapes(rate, 20_000).unwrap();
    assert_eq!(
        shapes.map(|shape| (shape.payload_len, shape.batch, shape.bursts, shape.pace)),
        [
            (1_000, 1, HOLD_LONE, Pace::Drained),
            (fragment, 1, HOLD_LONE, Pace::Drained),
            (fragment, HOLD_BATCH, HOLD_BURSTS, Pace::Every(200_000)),
            (fragment, HOLD_BATCH, HOLD_BURSTS, Pace::Every(111_112)),
        ]
    );
    assert!(shapes.iter().all(|shape| shape.turn_ns == 20_000));
    assert!(hold_shapes(0, 0).is_none());
    assert_eq!(hold_rate(Some("5000000000")), Some(5_000_000_000));
    assert_eq!(hold_rate(Some("18446744073709551615")), Some(u64::MAX));
    for refused in ["", "0", "+5", "5e9", " 5", "5 ", "18446744073709551616"] {
        assert_eq!(hold_rate(Some(refused)), None, "{refused:?}");
    }
    assert_eq!(hold_rate(None), None);
}
