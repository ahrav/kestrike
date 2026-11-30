//! The SPDK rig of the cell commands: each driver start and stop step returns its refusal as a value.

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::super::super::disk::SpdkDisk;
use super::super::{CONFIG, PATIENCE, TICK, Unreachable, address};
use super::cap::Capped;
use super::owner::{CellRig, Cut, Refused, variant};
use crate::bind::{Host, Mappings, OwnerLock, mappings_path};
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

pub(crate) fn no_iommu_allowed() -> bool {
    std::env::var("KESTRIKE_ALLOW_NO_IOMMU").is_ok_and(|value| value == "1")
}

pub(crate) fn bound(state: &Path) -> Result<(OwnerLock, Environment), Refused> {
    let path = mappings_path(state);
    let mappings = Mappings::read(&path).map_err(|_| Refused::new("mappings"))?;
    let (instance, boot) = Host::system()
        .instance_and_boot()
        .ok_or_else(|| Refused::new("host"))?;
    mappings
        .check_current(&instance, &boot)
        .map_err(|_| Refused::new("mappings"))?;
    let lock = OwnerLock::acquire(state).map_err(|_| Refused::new("lock"))?;
    // SAFETY: Any thread may call `sched_getcpu` to query its current CPU.
    let core = u32::try_from(unsafe { libc::sched_getcpu() }).map_err(|_| Refused::new("core"))?;
    let nvme = mappings.nvme.ok_or_else(|| Refused::new("mappings"))?;
    let allowed = [address(&nvme.bdf)];
    let env = Environment::initialize(&EnvConfig {
        core,
        hugepage_dir: Path::new(HUGEPAGES),
        allowed: &allowed,
    })
    .map_err(|_| Refused::new("environment"))?;
    Ok((lock, env))
}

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

pub(crate) fn finish(env: Environment, arena: BufferArena<TestPlatform>) -> Result<(), String> {
    let watchdog = Watchdog::arm(TEARDOWN, Arc::new(Unreachable))
        .map_err(|error| format!("watchdog {:?}", error.kind()))?;
    env.finish(&watchdog)
        .map_err(|_| "the environment stayed unfinished".to_owned())?;
    match arena.release() {
        Ok(crate::storage::Released::Complete) => Ok(()),
        _ => Err("the arena stayed held".to_owned()),
    }
}

pub(crate) struct Spdk<'a, 'l> {
    pub(crate) lock: &'l OwnerLock,
    pub(crate) env: &'a Environment,
    pub(crate) arena: &'a BufferArena<TestPlatform>,
    pub(crate) registration: Option<ArenaRegistration<'a>>,
    pub(crate) authorities: VecDeque<Result<ServingAuthority, Refused>>,
    pub(crate) serial: String,
    pub(crate) bytes: u64,
    pub(crate) unstopped: bool,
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
            .map_err(|_| Cut::new("device-stopped"))?;
        let watchdog =
            Watchdog::arm(TEARDOWN, Arc::new(Unreachable)).map_err(|_| Cut::new("watchdog"))?;
        let undone = registration
            .unregister(&watchdog)
            .map_err(|_| Cut::new("unregister"))?;
        disk.detach(&undone)
            .then_some(())
            .ok_or_else(|| Cut::new("detach"))
    }

    fn start(&mut self) -> Result<Capped<SpdkDisk<'l>>, Refused> {
        let policy = DmaPolicy {
            allow_no_iommu: no_iommu_allowed(),
        };
        let mut registration = ArenaRegistration::register(self.env, self.arena, policy)
            .map_err(|_| Refused::new("registration"))?;
        let limits = ReservationLimits::new(2, 2, 10, 10).map_err(|_| Refused::new("limits"))?;
        let pair = crate::failover::evidence::Pair {
            exhid: crate::failover::identity::Exhid::new([1; 16])
                .map_err(|_| Refused::new("pair"))?,
            key: crate::failover::identity::Key::decode((1 << 32) | 1)
                .map_err(|_| Refused::new("pair"))?,
        };
        let host = Host::system();
        let mut disk = SpdkDisk::attach_qualification(
            &host,
            self.lock,
            &mut registration,
            CONFIG,
            pair,
            limits,
        )
        .map_err(|error| Refused::new(variant(&error)))?;
        let ready = (registration.map().map_err(|_| "registration"))
            .and_then(|()| registration.verify().map_err(|_| "registration"))
            .and_then(|_| {
                disk.enable_reservations(&registration)
                    .map_err(|_| "reservations")
            })
            .and_then(|()| {
                let canary = (self.arena.acquire(PoolKind::ReadResponse)).map_err(|_| "canary")?;
                disk.canary(&registration, canary, Duration::from_secs(5))
                    .map(drop)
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

    fn authority(&mut self) -> Result<ServingAuthority, Refused> {
        (self.authorities.pop_front()).unwrap_or_else(|| Err(Refused::new("store")))
    }

    fn try_attach<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> Result<RigVolume<'s, 'a, Self::Disk>, Refused> {
        let disk = self.start()?;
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
