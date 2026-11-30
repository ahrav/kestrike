//! The SPDK rig of the cell commands: each driver start and stop step returns its refusal as a value.

use std::collections::VecDeque;
use std::io::Write;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::super::super::disk::SpdkDisk;
use super::super::{CONFIG, PATIENCE, TICK, Unreachable, address};
use super::cap::Capped;
use super::owner::{CellRig, Cut, Refused, Shape, variant};
use crate::bind::{Controller, DeviceKind, Host, MappingsError, NvmeBinding, OwnerLock};
use crate::native::{ArenaRegistration, DmaPolicy, EnvConfig, Environment, Watchdog};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::volume_fixture::BUFFER;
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

pub(crate) fn io_shape(storage: &Storage<TestPlatform>) -> Result<serde_json::Value, Refused> {
    Ok(serde_json::json!({
        "table_depth": DEPTH,
        "queue_depth_requested": CONFIG.queue_depth,
        "read_ops": storage.read_ops,
        "read_commands": storage.read_commands,
        "read_ahead": storage.read_ahead,
        "metadata_commands": storage.metadata_commands,
        "reservation_commands": limits()?.commands(),
        "buffer_bytes": BUFFER,
    }))
}

fn noted(step: &str, detail: &dyn std::fmt::Debug) {
    let mut err = std::io::stderr().lock();
    let _ = writeln!(err, "measure: {step}: {detail:?}").and_then(|()| err.flush());
}

pub(crate) fn no_iommu_allowed() -> bool {
    std::env::var("KESTRIKE_ALLOW_NO_IOMMU").is_ok_and(|value| value == "1")
}

pub(crate) fn standing(
    nvme: Option<&NvmeBinding>,
    eni: bool,
    check: Result<(), MappingsError>,
) -> Result<(&NvmeBinding, bool), String> {
    if eni {
        return Err("the mappings file records an ENI".to_owned());
    }
    let nvme = nvme.ok_or("the mappings file records no volume")?;
    if nvme.kind != DeviceKind::Ebs {
        return Err("the mappings file records a device of another kind".to_owned());
    }
    match check {
        Ok(()) => Ok((nvme, true)),
        Err(MappingsError::Boot) => Ok((nvme, false)),
        Err(error) => Err(format!("the mappings file: {error:?}")),
    }
}

pub(crate) fn admitted_volume(
    lock: &OwnerLock,
    (instance, boot): (&str, &str),
    serial: &str,
    whole: Option<&NvmeBinding>,
) -> Result<NvmeBinding, Refused> {
    let mappings = lock.mappings().map_err(|_| Refused::new("mappings"))?;
    let check = mappings.check_current(instance, boot);
    let admitted =
        |nvme: &NvmeBinding| nvme.serial == serial && whole.is_none_or(|expected| expected == nvme);
    match standing(mappings.nvme.as_ref(), mappings.eni.is_some(), check) {
        Ok((nvme, true)) if admitted(nvme) => Ok(nvme.clone()),
        Ok((_, true)) => Err(Refused::new("mappings-volume")),
        _ => Err(Refused::new("mappings")),
    }
}

/// Takes the owner lock, admits the mapped volume of this boot whose serial is `serial`, and starts the environment with that volume's address alone allowed.
pub(crate) fn same_namespace(controller: &Controller, expected: &NvmeBinding) -> bool {
    controller.nsid == expected.nsid
        && controller.sector_size == expected.sector_size
        && controller.capacity == expected.capacity
}

pub(crate) fn drawn(lock: &mut OwnerLock) -> Option<u64> {
    let drawn = authorities(lock, 1).pop_front()?.ok()?;
    Some(drawn.session().get())
}

pub(crate) fn bound(
    state: &Path,
    binding: &NvmeBinding,
) -> Result<(OwnerLock, Environment), Refused> {
    let lock = OwnerLock::acquire(state).map_err(|_| Refused::new("lock"))?;
    let (instance, boot) = Host::system()
        .instance_and_boot()
        .ok_or_else(|| Refused::new("host"))?;
    let nvme = admitted_volume(&lock, (&instance, &boot), &binding.serial, Some(binding))?;
    // SAFETY: Any thread may call `sched_getcpu` to query its current CPU.
    let core = u32::try_from(unsafe { libc::sched_getcpu() }).map_err(|_| Refused::new("core"))?;
    let allowed = [address(&nvme.bdf)];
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
    catch_unwind(AssertUnwindSafe(|| shape.arena(platform))).map_err(|_| Refused::new("arena"))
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
            catch_unwind(AssertUnwindSafe(|| crate::soak::tenure_authority(lock)))
                .map_err(|_| Refused::new("store"))
        })
        .collect()
}

/// Ends the environment, then releases the arena.
pub(crate) fn finish(env: Environment, arena: BufferArena<TestPlatform>) -> Result<(), String> {
    let watchdog = Watchdog::arm(TEARDOWN, Arc::new(Unreachable))
        .map_err(|error| format!("watchdog {:?}", error.kind()))?;
    env.finish(&watchdog)
        .inspect_err(|error| noted("environment", error))
        .map_err(|_| "the environment stayed unfinished".to_owned())?;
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
    pub(crate) env: &'a Environment,
    pub(crate) arena: &'a BufferArena<TestPlatform>,
    pub(crate) registration: Option<ArenaRegistration<'a>>,
    pub(crate) authorities: VecDeque<Result<ServingAuthority, Refused>>,
    pub(crate) serial: String,
    pub(crate) bytes: u64,
    pub(crate) unstopped: bool,
    pub(crate) io: Option<serde_json::Value>,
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
        let host = Host::system();
        let attached = SpdkDisk::attach_qualification(
            &host,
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
                noted("startup", &report);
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
        let (start, mut out) = (Instant::now(), Vec::with_capacity(8));
        let (_, disk) = crate::storage::volume_fixture::close_and_release(
            volume,
            |_| start.elapsed() < PATIENCE,
            |volume| {
                let _ = volume.poll_storage(0, &mut out);
                out.clear();
            },
        );
        self.stop_driver(disk).expect("the driver stops");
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
        (self.authorities.pop_front()).unwrap_or_else(|| Err(Refused::new("store")))
    }

    fn try_attach<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> Result<RigVolume<'s, 'a, Self::Disk>, Refused> {
        let disk = self.start()?;
        self.io = io_shape(storage).ok();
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
