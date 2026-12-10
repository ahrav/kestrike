//! The SPDK rig of the cell commands: each driver start and stop step returns its refusal as a value.

use std::collections::VecDeque;
use std::io::Write;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::super::super::disk::{SpdkAttachError, SpdkConfig, SpdkDisk};
use super::super::{CONFIG, PATIENCE, TICK, Unreachable, address};
use super::binding::{Host, OwnerLock, Recorded, admitted_volume, attach};
use super::cap::Capped;
use super::measure::{Untenured, marked};
use super::owner::{
    CellRig, Cpus, Cut, ENGINE_BUDGET, Refused, Shape, condemned, drawn_behind_zero,
    state_admitted, variant,
};
use super::phases::{Bench, Runner, Stretch};
use super::shape::Planner;
use crate::failover::evidence::Pair;
use crate::native::{
    ArenaRegistration, DmaPolicy, EnvConfig, Environment, RegistrationError, Watchdog,
};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::warm_cycle::{Captured, Patience, Rig, RigVolume};
use crate::storage::{
    BufferArena, Disk, EngineBudget, PoolKind, QuiesceStatus, ReadEvent, ReservationLimits,
    ServingAuthority, Storage, Volume,
};

const HUGEPAGES: &str = "/dev/hugepages";
const TEARDOWN: Duration = Duration::from_secs(30);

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
    reservation_commands: u32,
) -> serde_json::Value {
    serde_json::json!({
        "table_depth": depth,
        "queue_depth_requested": requested(depth).queue_depth,
        "read_ops": storage.read_ops,
        "read_commands": storage.read_commands,
        "read_ahead": storage.read_ahead,
        "metadata_commands": storage.metadata_commands,
        "reservation_commands": reservation_commands,
        "buffer_bytes": arena.config().pool(PoolKind::ReadResponse).buffer_len,
    })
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
    let drawn = drawn.unwrap_or_else(|| Err(Refused::new("store")));
    Ok(taken(lock, drawn)?.session().get())
}

/// A `store` refusal covers both a retirement marker naming the soak store and an error checking the marker.
fn drawable(lock: &OwnerLock) -> Result<(), Refused> {
    match condemned(lock.0.state_dir()) {
        Ok(false) => Ok(()),
        Ok(true) => {
            noted("store", &"the retirement marker names the soak store");
            Err(Refused::new("store"))
        }
        Err(cut) => {
            noted("store", &cut.what);
            Err(Refused::new("store"))
        }
    }
}

/// The authority of `drawn`, taken under `lock`. A refused draw, and a take that refuses, read `store`.
fn taken(
    lock: &OwnerLock,
    drawn: Result<super::binding::Draw, Refused>,
) -> Result<ServingAuthority, Refused> {
    let drawn = drawn?;
    drawable(lock)?;
    let drawn = drawn.take(&lock.0).map_err(|error| {
        noted("store", &error);
        Refused::new("store")
    })?;
    Ok(drawn.authority)
}

/// The authorities of `count` sessions drawn under `lock`, each taken as it is drawn: the queue a simulated rig takes its opens' authorities from.
pub(crate) fn taken_authorities(
    lock: &mut OwnerLock,
    count: usize,
) -> VecDeque<Result<ServingAuthority, Refused>> {
    let drawn = authorities(lock, count);
    drawn.into_iter().map(|drawn| taken(lock, drawn)).collect()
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
    read(lock.0.state_dir(), boot).map_err(Untenured::marked)?;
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

pub(crate) fn authorities(
    lock: &mut OwnerLock,
    count: usize,
) -> VecDeque<Result<super::binding::Draw, Refused>> {
    let admitted = drawable(lock);
    (0..count)
        .map(|_| {
            admitted.clone()?;
            let pair = crate::storage::gate_fixture::own();
            catch_unwind(AssertUnwindSafe(|| super::binding::draw(&mut lock.0, pair)))
                .map_err(|_| Refused::new("store"))
        })
        .collect()
}

pub(crate) fn held_dir(lock: &OwnerLock, dir: &Path) -> Result<PathBuf, Cut> {
    held_dir_with(lock, dir, || ())
}

/// `held_dir_with` returns `lock`'s state directory once `dir` resolves to it and [`state_admitted`] passes for `dir` and that directory. `resolved` runs between the resolution and `state_admitted`. Callers that use the returned path stay in the locked directory when an ancestor symlink in `dir` changes target.
pub(crate) fn held_dir_with(
    lock: &OwnerLock,
    dir: &Path,
    resolved: impl FnOnce(),
) -> Result<PathBuf, Cut> {
    let held = lock.0.state_dir();
    match std::fs::canonicalize(dir) {
        Ok(real) if real == held => {}
        Ok(_) => return Err(Cut::new("state-directory: the owner lock holds another")),
        Err(error) => return Err(Cut::new(format!("state-directory {:?}", error.kind()))),
    }
    resolved();
    state_admitted(dir, held)?;
    Ok(held.to_owned())
}

/// `Sessions` draws sessions for a run's opens from the soak store in the owner lock's state directory. Each draw requires exclusive access to the lock.
pub(crate) struct Sessions<'b> {
    lock: &'b mut OwnerLock,
    pub(crate) drawn: VecDeque<Result<super::binding::Draw, Refused>>,
}

impl<'b> Sessions<'b> {
    pub(crate) fn new(lock: &'b mut OwnerLock) -> Self {
        Self {
            lock,
            drawn: VecDeque::new(),
        }
    }

    /// The returned directory contains the soak store that supplies sessions for the run's opens.
    pub(crate) fn admits(&self, dir: &Path) -> Result<PathBuf, Cut> {
        held_dir(self.lock, dir)
    }

    /// Each draw replaces the previous sessions and reserves two per open: one for attach and one for cold fallback if the warm load is refused. Call `draw` immediately after zeroing completes so [`drawn_behind_zero`] can remove the store in the lock's state directory and retry once if a session is refused.
    pub(crate) fn draw(&mut self, opens: usize) -> Result<(), Cut> {
        self.drawn.clear();
        let count = opens.checked_mul(2).ok_or_else(|| Cut::new("sessions"))?;
        let lock = &mut *self.lock;
        let dir = lock.0.state_dir().to_owned();
        self.drawn = drawn_behind_zero(&dir, || authorities(lock, count))?;
        Ok(())
    }

    /// Takes every session of the last draw under the lock, in draw order, and returns their authorities.
    pub(crate) fn take(&mut self) -> VecDeque<Result<ServingAuthority, Refused>> {
        let drawn = std::mem::take(&mut self.drawn);
        drawn
            .into_iter()
            .map(|drawn| taken(self.lock, drawn))
            .collect()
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
            pair: crate::storage::gate_fixture::own(),
            records: None,
            failed: None,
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

    fn admits(&self, dir: &Path) -> Result<PathBuf, Cut> {
        self.sessions.admits(dir)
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
    pub(crate) authorities: VecDeque<Result<super::binding::Draw, Refused>>,
    /// The reservation pair the rig passes to `binding::attach`. Rigs whose `authorities` field holds sessions from `device::authorities` set `pair` to `gate_fixture::own()`. `try_attach` admits an authority whose `binding::authority_pair` equals `pair` and attaches under that value; a mismatch returns `Refused::new("pair")`.
    pub(crate) pair: Pair,
    pub(crate) records: Option<super::binding::Records>,
    pub(crate) failed: Option<String>,
    pub(crate) serial: String,
    pub(crate) run: String,
    pub(crate) cycle: u64,
    pub(crate) bytes: u64,
    pub(crate) depth: u16,
    pub(crate) unstopped: bool,
    pub(crate) io: Option<serde_json::Value>,
    pub(crate) started: Vec<crate::native::DmaReport>,
}

/// What admits a started driver's reads and writes. Under `Canary` the start reads the canary from the device.
/// Under `Gate` the start sends no medium command, and the driver refuses each read and write until
/// `Disk::admit_medium` receives a gate value for the driver's own pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Medium {
    Canary,
    Gate,
}

impl<'a, 'l> Spdk<'a, 'l> {
    fn halt(&mut self, disk: SpdkDisk<'l>) -> Result<(), Cut> {
        let halted = self.halted(disk);
        self.unstopped |= halted.is_err();
        halted
    }

    pub(super) fn admitted(&self, authority: &ServingAuthority) -> Result<Pair, Refused> {
        let pair = self.pair;
        if super::binding::authority_pair(authority) != Some(pair) {
            return Err(Refused::new("pair"));
        }
        Ok(pair)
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
        super::binding::detached(disk, &undone)
            .then_some(())
            .ok_or_else(|| Cut::new("detach"))
    }

    fn start(&mut self, pair: Pair) -> Result<Capped<SpdkDisk<'l>>, Refused> {
        self.start_by((pair, Medium::Canary), ArenaRegistration::register, attach)
    }

    pub(super) fn start_under(
        &mut self,
        authority: &ServingAuthority,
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
        let pair = self.admitted(authority)?;
        self.start_by((pair, Medium::Gate), register, bind)
    }

    pub(super) fn start_by(
        &mut self,
        (pair, medium): (Pair, Medium),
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
        let policy = DmaPolicy {
            allow_no_iommu: no_iommu_allowed(),
        };
        let limits = limits()?;
        let mut registration = register(self.env, self.arena, policy)
            .inspect_err(|error| noted("register", error))
            .inspect_err(|error| self.unstopped |= error.retained)
            .map_err(|_| Refused::new("registration"))?;
        let attached = bind(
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
                if medium == Medium::Gate {
                    return Ok(());
                }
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
        if self.failed.is_none()
            && let Some(records) = &mut self.records
            && let Err(failure) = super::binding::read_step(volume, records)
        {
            noted("read-step", &failure);
            self.failed = Some(format!("{failure:?}"));
            let _ = volume.close();
        }
        let _ = volume.poll_storage(0, out);
    }

    fn read_failure(&self) -> Option<String> {
        self.failed.clone()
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
        let drawn = (self.authorities.pop_front()).unwrap_or_else(|| Err(Refused::new("store")))?;
        let drawn = catch_unwind(AssertUnwindSafe(|| drawn.take(&self.lock.0)))
            .map_err(|_| Refused::new("store"))?
            .map_err(|error| {
                noted("store", &error);
                Refused::new("store")
            })?;
        self.records = drawn.records;
        Ok(drawn.authority)
    }

    fn records(&mut self) -> Option<&mut super::binding::Records> {
        self.records.as_mut()
    }

    fn try_attach<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> Result<RigVolume<'s, 'a, Self::Disk>, Refused> {
        let disk = self.start_under(&authority, ArenaRegistration::register, attach)?;
        let reserved = disk
            .reservation_limits()
            .map_or(0, |limits| limits.commands());
        self.io = Some(io_shape(storage, self.arena, self.depth, reserved));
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

    fn driver(&mut self) -> Result<Self::Disk, Refused> {
        self.start(self.pair)
    }

    fn service(&mut self) {}

    fn stop_driver(&mut self, disk: Self::Disk) -> Result<(), Cut> {
        self.halt(disk.into_inner())
    }
}
