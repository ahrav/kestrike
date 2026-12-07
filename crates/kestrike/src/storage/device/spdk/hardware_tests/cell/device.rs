//! The SPDK rig of the cell commands: each driver start and stop step returns its refusal as a value.

use std::collections::VecDeque;
use std::io::Write;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::super::super::disk::{SpdkConfig, SpdkDisk};
use super::super::{CONFIG, PATIENCE, TICK, Unreachable, address};
use super::binding::{Host, OwnerLock, Recorded, admitted_volume, attach, private_state_dir};
use super::cap::Capped;
use super::measure::{Untenured, marked};
use super::owner::{CellRig, Cpus, Cut, ENGINE_BUDGET, Refused, Shape, drawn_behind_zero, variant};
use super::phases::{Bench, Runner, Stretch};
use super::shape::Planner;
use crate::native::{ArenaRegistration, DmaPolicy, EnvConfig, Environment, Watchdog};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::warm_cycle::{Captured, Patience, Rig, RigVolume};
use crate::storage::{
    BufferArena, Disk, EngineBudget, PoolKind, QuiesceStatus, ReadEvent, ReservationLimits,
    ServingAuthority, Storage, Volume,
};

const HUGEPAGES: &str = "/dev/hugepages";
const TEARDOWN: Duration = Duration::from_secs(30);
pub(crate) const DEVICE_DIR: &str = "/var/lib/kestrike-cell";
const HOST_ROOT: &str = "/proc/1/root";

/// `Viewed` reads the device number, the inode number and the mount id of the entry a path names.
pub(crate) type Viewed<'v> = &'v dyn Fn(&Path) -> std::io::Result<(u64, u64, u64)>;

/// `viewed` follows symbolic links and reads the device number, inode number, and mount ID through one `O_PATH` descriptor.
pub(crate) fn viewed(path: &Path) -> std::io::Result<(u64, u64, u64)> {
    viewed_by(path, &identified)
}

/// `Identified` reads the device number, the inode number and the mount id of an open descriptor.
pub(crate) type Identified<'i> = &'i dyn Fn(&std::fs::File) -> std::io::Result<(u64, u64, u64)>;

pub(crate) fn viewed_by(path: &Path, read: Identified<'_>) -> std::io::Result<(u64, u64, u64)> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = (std::fs::OpenOptions::new().read(true))
        .custom_flags(libc::O_PATH)
        .open(path)?;
    read(&file).map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => std::io::ErrorKind::InvalidData.into(),
        _ => error,
    })
}

/// `identified` returns `(device number, inode number, mount ID)` for `file`. It returns `InvalidData` if `statx` omits `STATX_MNT_ID` from the result mask.
fn identified(file: &std::fs::File) -> std::io::Result<(u64, u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    use std::os::unix::io::AsRawFd;
    let meta = file.metadata()?;
    let mut found = std::mem::MaybeUninit::<libc::statx>::uninit();
    let flags = libc::AT_EMPTY_PATH | libc::AT_NO_AUTOMOUNT;
    let (fd, mask) = (file.as_raw_fd(), libc::STATX_MNT_ID);
    // SAFETY: the path is a NUL-terminated empty string and `found` is writable for one `statx` record.
    let result = unsafe { libc::statx(fd, c"".as_ptr(), flags, mask, found.as_mut_ptr()) };
    if result != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: a zero result means the kernel filled the whole record.
    let found = unsafe { found.assume_init() };
    if found.stx_mask & mask == 0 {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    Ok((meta.dev(), meta.ino(), found.stx_mnt_id))
}

/// `admitted_device_dir` refuses with `parent` unless `dir` has a file name and an absolute parent whose join with that name exactly matches `dir`. A trailing separator fails this check. The parent must pass [`private_state_dir`] for `owner`. The function refuses a symbolic link with `view <kind>`, using the error kind from `viewed(dir)` or `InvalidData` on success. The caller and process 1 must see matching device numbers, inode numbers, and mount IDs for the mount namespace, root, parent, and `dir`. Paired `NotFound` results match only when the pair permits absence. If `dir` exists, the function refuses an immediate subdirectory with `entry directory` and reports listing or file-type errors as `view <kind>`. Failed checks produce a `device-directory` refusal.
pub(crate) fn admitted_device_dir<'d>(
    dir: &'d Path,
    owner: u32,
    viewed: Viewed<'_>,
) -> Result<&'d Path, Refused> {
    let refused = |reason: String| Refused {
        reason: Some(reason),
        ..Refused::new("device-directory")
    };
    let (parent, name) = (dir.parent())
        .filter(|parent| parent.is_absolute())
        .zip(dir.file_name())
        .filter(|(parent, name)| parent.join(name).as_os_str() == dir.as_os_str())
        .ok_or_else(|| refused("parent".to_owned()))?;
    private_state_dir(parent, owner)
        .map_err(|shared| refused(format!("parent {}", shared.display())))?;
    let view = |kind: std::io::ErrorKind| refused(format!("view {kind:?}"));
    match std::fs::symlink_metadata(dir) {
        Ok(meta) if meta.is_symlink() => {
            let followed = viewed(dir).err().map(|error| error.kind());
            return Err(view(followed.unwrap_or(std::io::ErrorKind::InvalidData)));
        }
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            return Err(view(error.kind()));
        }
        _ => {}
    }
    let host = Path::new(HOST_ROOT).join(parent.strip_prefix("/").unwrap_or(parent));
    let pairs = [
        (
            Path::new("/proc/thread-self/ns/mnt"),
            Path::new("/proc/1/ns/mnt").to_owned(),
            false,
        ),
        (
            Path::new("/proc/thread-self/root"),
            Path::new(HOST_ROOT).to_owned(),
            false,
        ),
        (parent, host.clone(), false),
        (dir, host.join(name), true),
    ];
    let standing = |path: &Path, absent: bool| match viewed(path) {
        Ok(view) => Ok(Some(view)),
        Err(error) if absent && error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.kind()),
    };
    let mut stands = false;
    for (caller, host, absent) in &pairs {
        let seen = standing(caller, *absent).map_err(view)?;
        let hosted = standing(host, *absent);
        let hosted = hosted.map_err(|kind| refused(format!("host view {kind:?}")))?;
        if seen != hosted {
            return Err(refused("mount view".to_owned()));
        }
        stands = seen.is_some();
    }
    if stands {
        for entry in std::fs::read_dir(dir).map_err(|error| view(error.kind()))? {
            let kind = entry.and_then(|entry| entry.file_type());
            if kind.map_err(|error| view(error.kind()))?.is_dir() {
                return Err(refused("entry directory".to_owned()));
            }
        }
    }
    Ok(dir)
}

pub(crate) fn limits() -> Result<ReservationLimits, Refused> {
    ReservationLimits::new(2, 2, 10, 10).map_err(|_| Refused::new("limits"))
}

pub(crate) fn requested(depth: u16) -> SpdkConfig {
    SpdkConfig {
        queue_depth: CONFIG.queue_depth.max(u32::from(depth)),
        ..CONFIG
    }
}

pub(crate) fn io_shape(
    storage: &Storage<TestPlatform>,
    arena: &BufferArena<TestPlatform>,
    depth: u16,
) -> Result<serde_json::Value, Refused> {
    Ok(serde_json::json!({
        "table_depth": depth,
        "queue_depth_requested": requested(depth).queue_depth,
        "read_ops": storage.read_ops,
        "read_commands": storage.read_commands,
        "read_ahead": storage.read_ahead,
        "metadata_commands": storage.metadata_commands,
        "reservation_commands": limits()?.commands(),
        "buffer_bytes": arena.config().pool(PoolKind::ReadResponse).buffer_len,
    }))
}

fn noted(step: &str, detail: &dyn std::fmt::Debug) {
    let mut err = std::io::stderr().lock();
    let _ = writeln!(err, "measure: {step}: {detail:?}").and_then(|()| err.flush());
}

pub(crate) fn reported(started: &mut Vec<crate::native::DmaReport>) {
    for report in started.drain(..) {
        noted("startup", &report);
    }
}

pub(crate) fn no_iommu_allowed() -> bool {
    allows_no_iommu(std::env::var("KESTRIKE_ALLOW_NO_IOMMU").ok().as_deref())
}

pub(crate) fn drawn(lock: &mut OwnerLock) -> Result<u64, Refused> {
    let drawn = authorities(lock, 1).pop_front();
    let drawn = drawn.unwrap_or_else(|| Err(Refused::new("store")))?;
    Ok(drawn.session().get())
}

pub(crate) fn bound(
    state: &Path,
    binding: &Recorded,
    boot: &str,
    cpus: Option<Cpus>,
) -> Result<(OwnerLock, Environment), Untenured> {
    unmarked(
        &Host::system(),
        (state, boot),
        binding,
        marked,
        started(cpus),
    )
}

pub(crate) fn unmarked<E>(
    host: &Host,
    (state, boot): (&Path, &str),
    binding: &Recorded,
    read: impl FnOnce(&Path, &str) -> Result<(), String>,
    start: impl FnOnce(&Recorded) -> Result<E, Refused>,
) -> Result<(OwnerLock, E), Untenured> {
    let refused = |refused: Refused| Untenured::refused(refused.code);
    let (lock, nvme) = attachable(host, state, binding).map_err(refused)?;
    read(state, boot).map_err(Untenured::marked)?;
    let env = start(&nvme).map_err(refused)?;
    Ok((lock, env))
}

pub(crate) fn started(
    cpus: Option<Cpus>,
) -> impl FnOnce(&Recorded) -> Result<Environment, Refused> {
    initialized(cpus, Environment::initialize)
}

pub(crate) fn initialized<E, F>(
    cpus: Option<Cpus>,
    initialize: impl FnOnce(&EnvConfig<'_>) -> Result<E, F>,
) -> impl FnOnce(&Recorded) -> Result<E, Refused> {
    move |nvme| {
        let core = cpus.ok_or_else(|| Refused::new("recovery-cpus"))?.owner();
        let allowed = [address(nvme.bdf())];
        initialize(&EnvConfig {
            core,
            hugepage_dir: Path::new(HUGEPAGES),
            allowed: &allowed,
        })
        .map_err(|_| Refused::new("environment"))
    }
}

pub(crate) fn arena(
    shape: &Shape,
    platform: TestPlatform,
) -> Result<BufferArena<TestPlatform>, Refused> {
    (shape.try_arena(platform)).map_err(|why| Refused::new(format!("arena {why}")))
}

pub(crate) fn allows_no_iommu(value: Option<&str>) -> bool {
    value == Some("1")
}

/// `attachable` holds the owner lock through host identification and volume admission, then transfers the lock to the caller on success.
pub(crate) fn attachable(
    host: &Host,
    state: &Path,
    binding: &Recorded,
) -> Result<(OwnerLock, Recorded), Refused> {
    let lock = OwnerLock::acquire(state).map_err(|_| Refused::new("lock"))?;
    let (instance, boot) = host
        .instance_and_boot()
        .ok_or_else(|| Refused::new("host"))?;
    let nvme = admitted_volume(&lock, (&instance, &boot), binding.serial(), Some(binding))?;
    Ok((lock, nvme))
}

pub(crate) fn unbound(env: Environment) -> Result<(), String> {
    let watchdog = Watchdog::arm(TEARDOWN, Arc::new(Unreachable))
        .map_err(|error| format!("watchdog {:?}", error.kind()))?;
    env.finish(&watchdog)
        .map(drop)
        .inspect_err(|error| noted("environment", error))
        .map_err(|_| "the environment stayed unfinished".to_owned())
}

/// Draws `count` fixture authorities in session order; a draw the store refuses unwinds inside `tenure_authority` and reads `Refused` with the code `store`.
pub(crate) fn authorities(
    lock: &mut OwnerLock,
    count: usize,
) -> VecDeque<Result<ServingAuthority, Refused>> {
    (0..count)
        .map(|_| {
            catch_unwind(AssertUnwindSafe(|| {
                crate::soak::tenure_authority(&mut lock.0)
            }))
            .map_err(|_| Refused::new("store"))
        })
        .collect()
}

/// The sessions of a run's opens, drawn from the soak store of `state` under the owner lock. A draw borrows the lock exclusively, so no driver holds a borrow of the lock while the draw runs.
pub(crate) struct Sessions<'b> {
    lock: &'b mut OwnerLock,
    state: &'b Path,
    pub(crate) drawn: VecDeque<Result<ServingAuthority, Refused>>,
}

impl<'b> Sessions<'b> {
    pub(crate) fn new(lock: &'b mut OwnerLock, state: &'b Path) -> Self {
        Self {
            lock,
            state,
            drawn: VecDeque::new(),
        }
    }

    /// Drops every session of an earlier draw, then draws two for each of `opens` opens: the one an open attaches under and the one its cold fallback takes behind a refused warm load. The caller draws directly behind a zeroing that ran to its end; a refused draw is recovered as [`drawn_behind_zero`] states.
    pub(crate) fn draw(&mut self, opens: usize) -> Result<(), Cut> {
        self.drawn.clear();
        let count = opens.checked_mul(2).ok_or_else(|| Cut::new("sessions"))?;
        let lock = &mut *self.lock;
        self.drawn = drawn_behind_zero(self.state, || authorities(lock, count))?;
        Ok(())
    }
}

/// The bench of a measured run over the bound volume. Each stretch runs over a fresh [`Spdk`] whose drivers borrow the owner lock shared, and a draw borrows the lock exclusively between two stretches. `unstopped` is set once a stretch left a registration or an unproven driver stop behind; the bench then refuses every further stretch and draw.
pub(crate) struct Bound<'a, 'b> {
    pub(crate) sessions: Sessions<'b>,
    pub(crate) env: &'a Environment,
    pub(crate) arena: &'a BufferArena<TestPlatform>,
    pub(crate) serial: String,
    pub(crate) run: String,
    pub(crate) cycle: u64,
    pub(crate) bytes: u64,
    pub(crate) depth: u16,
    pub(crate) unstopped: bool,
    pub(crate) io: Option<serde_json::Value>,
    pub(crate) started: Vec<crate::native::DmaReport>,
}

impl Bound<'_, '_> {
    fn stopped(&self) -> Result<(), Cut> {
        match self.unstopped {
            true => Err(Cut::unproven("a driver's stop is unproven")),
            false => Ok(()),
        }
    }
}

impl<'a> Bench<'a> for Bound<'a, '_> {
    fn over<C: FnMut() -> Option<u64>>(
        &mut self,
        run: &mut Runner<'_, C>,
        stretch: Stretch,
    ) -> Result<(), Cut> {
        self.stopped()?;
        let mut rig = Spdk {
            lock: &*self.sessions.lock,
            host: Host::system(),
            env: self.env,
            arena: self.arena,
            registration: None,
            authorities: std::mem::take(&mut self.sessions.drawn),
            serial: self.serial.clone(),
            run: self.run.clone(),
            cycle: self.cycle,
            bytes: self.bytes,
            depth: self.depth,
            unstopped: false,
            io: None,
            started: std::mem::take(&mut self.started),
        };
        let ended = run.stretch(&mut rig, stretch);
        let Spdk {
            registration,
            authorities,
            unstopped,
            io,
            started,
            ..
        } = rig;
        self.unstopped = unstopped || registration.is_some();
        self.io = io.or(self.io.take());
        (self.sessions.drawn, self.started) = (authorities, started);
        ended
    }

    fn draw(&mut self, opens: usize) -> Result<(), Cut> {
        self.stopped()?;
        self.sessions.draw(opens)
    }
}

/// Ends the environment, then releases the arena.
pub(crate) fn finish(env: Environment, arena: BufferArena<TestPlatform>) -> Result<(), String> {
    unbound(env)?;
    match arena.release() {
        Ok(crate::storage::Released::Complete) => Ok(()),
        Ok(partial) => {
            noted("arena", &partial);
            Err("the arena stayed held".to_owned())
        }
        Err(blocked) => {
            noted("arena", &blocked);
            Err("the arena stayed held".to_owned())
        }
    }
}

/// The rig over the bound volume: `registration` holds the arena's registration between a driver's start and its stop, and `unstopped` is set once a driver's stop or a registration's undo failed.
pub(crate) struct Spdk<'a, 'l> {
    pub(crate) lock: &'l OwnerLock,
    pub(crate) host: Host,
    pub(crate) env: &'a Environment,
    pub(crate) arena: &'a BufferArena<TestPlatform>,
    pub(crate) registration: Option<ArenaRegistration<'a>>,
    pub(crate) authorities: VecDeque<Result<ServingAuthority, Refused>>,
    pub(crate) serial: String,
    pub(crate) run: String,
    pub(crate) cycle: u64,
    pub(crate) bytes: u64,
    pub(crate) depth: u16,
    pub(crate) unstopped: bool,
    pub(crate) io: Option<serde_json::Value>,
    pub(crate) started: Vec<crate::native::DmaReport>,
}

impl<'a, 'l> Spdk<'a, 'l> {
    fn halt(&mut self, disk: SpdkDisk<'l>) -> Result<(), Cut> {
        let halted = self.halted(disk);
        self.unstopped |= halted.is_err();
        halted
    }

    fn halted(&mut self, mut disk: SpdkDisk<'l>) -> Result<(), Cut> {
        let start = Instant::now();
        while disk.quiesce() != QuiesceStatus::Stopped {
            if start.elapsed() >= PATIENCE {
                return Err(Cut::new("driver-stop"));
            }
        }
        let mut registration =
            (self.registration.take()).ok_or_else(|| Cut::new("registration"))?;
        let stopped = disk.stop_proof().ok_or_else(|| Cut::new("stop-proof"))?;
        registration
            .device_stopped(stopped)
            .inspect_err(|error| noted("device-stopped", error))
            .map_err(|_| Cut::new("device-stopped"))?;
        let watchdog =
            Watchdog::arm(TEARDOWN, Arc::new(Unreachable)).map_err(|_| Cut::new("watchdog"))?;
        let undone = registration
            .unregister(&watchdog)
            .inspect_err(|retained| noted("unregister", &retained.error))
            .map_err(|_| Cut::new("unregister"))?;
        disk.detach(&undone)
            .then_some(())
            .ok_or_else(|| Cut::new("detach"))
    }

    fn start(&mut self) -> Result<Capped<SpdkDisk<'l>>, Refused> {
        let policy = DmaPolicy {
            allow_no_iommu: no_iommu_allowed(),
        };
        let limits = limits()?;
        let pair = crate::failover::evidence::Pair {
            exhid: crate::failover::identity::Exhid::new([1; 16])
                .map_err(|_| Refused::new("pair"))?,
            key: crate::failover::identity::Key::decode((1 << 32) | 1)
                .map_err(|_| Refused::new("pair"))?,
        };
        let mut registration = ArenaRegistration::register(self.env, self.arena, policy)
            .inspect_err(|error| noted("register", error))
            .map_err(|_| Refused::new("registration"))?;
        let attached = attach(
            &self.host,
            self.lock,
            &mut registration,
            requested(self.depth),
            pair,
            limits,
        );
        let mut disk = match attached {
            Ok(disk) => disk,
            Err(error) => {
                noted("attach", &error);
                let undone = (Watchdog::arm(TEARDOWN, Arc::new(Unreachable)).ok())
                    .and_then(|watchdog| registration.unregister(&watchdog).ok());
                self.unstopped |= undone.is_none();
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
                self.started.push(report);
                disk.enable_reservations(&registration)
                    .inspect_err(|error| noted("reservations", error))
                    .map_err(|_| "reservations")
            })
            .and_then(|()| {
                let canary = (self.arena.acquire(PoolKind::ReadResponse))
                    .inspect_err(|error| noted("canary", error))
                    .map_err(|_| "canary")?;
                disk.canary(&registration, canary, Duration::from_secs(5))
                    .map(drop)
                    .inspect_err(|error| noted("canary", error))
                    .map_err(|_| "canary")
            });
        self.registration = Some(registration);
        let refusal = match ready {
            Ok(()) => match Capped::new(disk, self.bytes) {
                Ok(capped) => return Ok(capped),
                Err((error, inner)) => {
                    disk = inner;
                    variant(&error)
                }
            },
            Err(word) => word.to_owned(),
        };
        let _ = self.halt(disk);
        Err(Refused::new(refusal))
    }
}

impl<'a, 'l> Rig<'a> for Spdk<'a, 'l> {
    type Disk = Capped<SpdkDisk<'l>>;

    const PATIENCE: Patience = Patience::Wall(PATIENCE);

    fn attach<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> RigVolume<'s, 'a, Self::Disk> {
        self.try_attach(storage, authority).expect("attach")
    }

    fn step(&mut self, volume: &mut RigVolume<'_, 'a, Self::Disk>, out: &mut Vec<ReadEvent<'a>>) {
        let _ = volume.poll_storage(0, out);
    }

    fn fault(&mut self, volume: RigVolume<'_, 'a, Self::Disk>, _: Captured) {
        self.close(volume);
    }

    fn close(&mut self, volume: RigVolume<'_, 'a, Self::Disk>) {
        super::owner::shut(self, volume).expect("the driver stops");
    }
}

impl<'a, 'l> CellRig<'a> for Spdk<'a, 'l> {
    fn arena(&self) -> &'a BufferArena<TestPlatform> {
        self.arena
    }

    fn serial(&self) -> &str {
        &self.serial
    }

    fn cap(&self) -> u64 {
        self.bytes
    }

    fn scope(&self) -> (&str, u64) {
        (&self.run, self.cycle)
    }

    fn planner(&self) -> Planner {
        Planner {
            table_depth: self.depth,
            tick: TICK,
            budget: ENGINE_BUDGET,
        }
    }

    fn authority(&mut self) -> Result<ServingAuthority, Refused> {
        (self.authorities.pop_front()).unwrap_or_else(|| Err(Refused::new("store")))
    }

    fn try_attach<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> Result<RigVolume<'s, 'a, Self::Disk>, Refused> {
        let disk = self.start()?;
        self.io = io_shape(storage, self.arena, self.depth).ok();
        let clock = crate::storage::portable::scripted::ScriptedClock::trusted();
        let mut budget = EngineBudget::new(ENGINE_BUDGET);
        match Volume::attach(
            storage,
            self.arena,
            disk,
            clock,
            authority,
            self.depth,
            TICK,
            &mut budget,
        ) {
            Ok(volume) => Ok(volume),
            Err((error, disk)) => {
                let _ = self.stop_driver(disk);
                Err(Refused::new(variant(&error)))
            }
        }
    }

    /// During and between device tenures, including across reboots, the operator must keep `DEVICE_DIR` and its parent visible at their original paths and ensure each path continues to resolve to its original directory.
    fn device_dir(&self) -> Result<&Path, Refused> {
        admitted_device_dir(Path::new(DEVICE_DIR), 0, &viewed)
    }

    fn driver(&mut self) -> Result<Self::Disk, Refused> {
        self.start()
    }

    fn service(&mut self) {}

    fn stop_driver(&mut self, disk: Self::Disk) -> Result<(), Cut> {
        self.halt(disk.into_inner())
    }
}
