//! The SPDK rig of the cell commands: each driver start and stop step returns its refusal as a value.

use std::collections::VecDeque;
use std::io::Write;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::super::super::disk::SpdkDisk;
use super::super::{CONFIG, PATIENCE, TICK, Unreachable, address};
use super::binding::{Host, OwnerLock, Recorded, admitted_volume, attach};
use super::cap::Capped;
use super::owner::{BUFFER_BYTES, CellRig, Cut, Refused, Shape, variant};
use crate::native::{ArenaRegistration, DmaPolicy, EnvConfig, Environment, Watchdog};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::warm_cycle::{Captured, Patience, Rig, RigVolume};
use crate::storage::{
    BufferArena, Disk, EngineBudget, PoolKind, QuiesceStatus, ReadEvent, ReservationLimits,
    ServingAuthority, Storage, Volume,
};

const DEPTH: u16 = 8;
const HUGEPAGES: &str = "/dev/hugepages";
const TEARDOWN: Duration = Duration::from_secs(30);

fn limits() -> Result<ReservationLimits, Refused> {
    ReservationLimits::new(2, 2, 10, 10).map_err(|_| Refused::new("limits"))
}

pub(crate) fn io_shape(
    storage: &Storage<TestPlatform>,
    reservation_commands: u32,
) -> Result<serde_json::Value, Refused> {
    Ok(serde_json::json!({
        "table_depth": DEPTH,
        "queue_depth_requested": CONFIG.queue_depth,
        "read_ops": storage.read_ops,
        "read_commands": storage.read_commands,
        "read_ahead": storage.read_ahead,
        "metadata_commands": storage.metadata_commands,
        "reservation_commands": reservation_commands,
        "buffer_bytes": BUFFER_BYTES,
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

pub(crate) fn drawn(lock: &mut OwnerLock) -> Option<u64> {
    let drawn = authorities(lock, 1).pop_front()?.ok()?;
    let drawn = catch_unwind(AssertUnwindSafe(|| drawn.take(&lock.0)))
        .ok()?
        .ok()?;
    Some(drawn.authority.session().get())
}

pub(crate) fn bound(state: &Path, binding: &Recorded) -> Result<(OwnerLock, Environment), Refused> {
    let (lock, nvme) = attachable(&Host::system(), state, binding)?;
    // SAFETY: Any thread may call `sched_getcpu` to query its current CPU.
    let core = u32::try_from(unsafe { libc::sched_getcpu() }).map_err(|_| Refused::new("core"))?;
    let allowed = [address(nvme.bdf())];
    let env = Environment::initialize(&EnvConfig {
        core,
        hugepage_dir: Path::new(HUGEPAGES),
        allowed: &allowed,
    })
    .map_err(|_| Refused::new("environment"))?;
    Ok((lock, env))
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
) -> VecDeque<Result<crate::soak::Draw, Refused>> {
    (0..count)
        .map(|_| {
            let pair = pair()?;
            catch_unwind(AssertUnwindSafe(|| crate::soak::draw(&mut lock.0, pair)))
                .map_err(|_| Refused::new("store"))
        })
        .collect()
}

fn pair() -> Result<crate::failover::evidence::Pair, Refused> {
    Ok(crate::failover::evidence::Pair {
        exhid: crate::failover::identity::Exhid::new([1; 16]).map_err(|_| Refused::new("pair"))?,
        key: crate::failover::identity::Key::decode((1 << 32) | 1)
            .map_err(|_| Refused::new("pair"))?,
    })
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
    pub(crate) authorities: VecDeque<Result<crate::soak::Draw, Refused>>,
    pub(crate) records: Option<crate::soak::Records>,
    pub(crate) failed: Option<String>,
    pub(crate) serial: String,
    pub(crate) bytes: u64,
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
        let pair = pair()?;
        let mut registration = ArenaRegistration::register(self.env, self.arena, policy)
            .inspect_err(|error| noted("register", error))
            .map_err(|_| Refused::new("registration"))?;
        let attached = attach(
            &self.host,
            self.lock,
            &mut registration,
            CONFIG,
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
        if self.failed.is_none()
            && let Some(records) = &mut self.records
            && let Err(failure) = crate::soak::read_step(volume, records)
        {
            noted("read-step", &failure);
            self.failed = Some(format!("{failure:?}"));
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

    fn records(&mut self) -> Option<&mut crate::soak::Records> {
        self.records.as_mut()
    }

    fn try_attach<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> Result<RigVolume<'s, 'a, Self::Disk>, Refused> {
        let disk = self.start()?;
        let reserved = disk
            .reservation_limits()
            .map_or(0, |limits| limits.commands());
        self.io = io_shape(storage, reserved).ok();
        let clock = crate::storage::portable::scripted::ScriptedClock::trusted();
        let mut budget = EngineBudget::new(1 << 28);
        match Volume::attach(
            storage,
            self.arena,
            disk,
            clock,
            authority,
            DEPTH,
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
        self.start()
    }

    fn service(&mut self) {}

    fn stop_driver(&mut self, disk: Self::Disk) -> Result<(), Cut> {
        self.halt(disk.into_inner())
    }
}
