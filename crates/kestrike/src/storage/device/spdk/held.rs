//! [`HeldDrive`] attaches a local drive for the holder that lends its ranges to several owners.
//!
//! Invariants:
//!
//! - LOCAL-ALONE: [`HeldDrive`] checks before any native call that the device's reach is [`Reach::Instance`].
//! - AUTHORITY-PER-RANGE: each lent range installs its owner's record.
//! - HEAD-ALONE: the driver withholds the medium until the split, which reads the drive's first two root slots.

use std::mem::ManuallyDrop;
use std::time::Duration;

use super::super::native::{Native, Spdk};
use super::super::withheld::{Handed, StopCause, Stopped};
use super::drive::{Drive, HeadRead, LendRefusal};
use super::{BoundClaim, Checked, SpdkAttachError, SpdkConfig, SpdkDisk};
use crate::bind::{Host, Mappings, OwnerLock, identity_reach};
use crate::failover::admission::AdmissionError;
use crate::failover::records::Reach;
use crate::host::several_start::Readied;
use crate::native::{ArenaRegistration, DeviceStopped, DriveStage, Unregistered};
use crate::storage::device::attaches_kind;
use crate::storage::{BufferArena, IdentityPart, Platform, PoolKind};

const PATIENCE: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeldRefusal {
    Attach(SpdkAttachError),
    Buffer,
    Split(LendRefusal),
    Stop(StopCause),
    Detach,
    Empty,
}

enum Place<'l, N: Native> {
    Empty,
    Claimed(BoundClaim),
    Attached(SpdkDisk<'l, N>),
    Stopped(Stopped<'l, N>),
}

pub struct HeldDrive<'l, N: Native = Spdk> {
    host: &'l Host,
    lock: &'l OwnerLock,
    inventory: &'l Mappings,
    config: SpdkConfig,
    count: u8,
    units: u64,
    place: Place<'l, N>,
}

impl<'l, N: Native> HeldDrive<'l, N> {
    pub fn of(
        host: &'l Host,
        ready: &'l Readied,
        config: SpdkConfig,
        count: u8,
        units: u64,
    ) -> Self {
        Self::new((host, ready.lock(), ready.drive()), config, count, units)
    }

    pub(crate) fn new(
        (host, lock, inventory): (&'l Host, &'l OwnerLock, &'l Mappings),
        config: SpdkConfig,
        count: u8,
        units: u64,
    ) -> Self {
        Self {
            host,
            lock,
            inventory,
            config,
            count,
            units,
            place: Place::Empty,
        }
    }

    fn taken(&mut self) -> Place<'l, N> {
        std::mem::replace(&mut self.place, Place::Empty)
    }

    fn whole(&self) -> SpdkConfig {
        let pairs = self.config.queue_pairs;
        SpdkConfig {
            queue_pairs: pairs.saturating_mul(u32::from(self.count)),
            slice: None,
            ..self.config
        }
    }
}

impl<'l, P: Platform, N: Native> DriveStage<'l, P, N> for HeldDrive<'l, N> {
    type Error = HeldRefusal;

    fn claim(&mut self) -> Result<(), HeldRefusal> {
        let absent = SpdkAttachError::Identity(IdentityPart::Record);
        let Some(entry) = &self.inventory.nvme else {
            return Err(HeldRefusal::Attach(absent));
        };
        let local = identity_reach(entry.kind, entry.pci) == Reach::Instance;
        if !local || !attaches_kind(entry.kind, entry.pci) {
            let refused = SpdkAttachError::Authority(AdmissionError::Binding);
            return Err(HeldRefusal::Attach(refused));
        }
        let claimed = BoundClaim::acquire(self.host, entry, self.inventory.marks.nvme);
        self.place = Place::Claimed(claimed.map_err(HeldRefusal::Attach)?);
        Ok(())
    }

    fn attach(&mut self, registration: &mut ArenaRegistration<'_>) -> Result<(), HeldRefusal> {
        let (Place::Claimed(claim), Some(nvme)) = (self.taken(), &self.inventory.nvme) else {
            return Err(HeldRefusal::Empty);
        };
        let read = Checked::Read {
            instance: &self.inventory.instance,
            boot: &self.inventory.boot,
            nvme,
        };
        let claimed = (None, Some(claim.0), None);
        let (host, config) = (self.host, self.whole());
        let attached =
            SpdkDisk::connect_locked(host, self.lock, registration, config, read, claimed);
        let mut disk = attached.map_err(HeldRefusal::Attach)?;
        disk.medium_withheld = true;
        self.place = Place::Attached(disk);
        Ok(())
    }

    fn split(
        &mut self,
        registration: &ArenaRegistration<'_>,
        arena: &BufferArena<P>,
    ) -> Result<Drive<'l, N>, HeldRefusal> {
        let (Place::Attached(mut disk), Some(entry)) = (self.taken(), &self.inventory.nvme) else {
            return Err(HeldRefusal::Empty);
        };
        let Ok(buffer) = arena.acquire(PoolKind::ReadResponse) else {
            self.place = Place::Attached(disk);
            return Err(HeldRefusal::Buffer);
        };
        disk.medium_withheld = false;
        let head = HeadRead {
            registration,
            buffer,
            units: self.units,
            bound: PATIENCE,
        };
        Drive::over(disk, self.config, entry, self.count, head).map_err(|(refusal, disk)| {
            self.place = Place::Attached(*disk);
            HeldRefusal::Split(refusal)
        })
    }

    fn stop(&mut self) -> Result<DeviceStopped, HeldRefusal> {
        let Place::Attached(disk) = self.taken() else {
            return Err(HeldRefusal::Empty);
        };
        let stopped = Handed::Driver(disk).stop(PATIENCE);
        let mut stopped = stopped.map_err(|unproven| {
            let unproven = ManuallyDrop::new(unproven);
            HeldRefusal::Stop(unproven.cause)
        })?;
        let proof = stopped.proof();
        self.place = Place::Stopped(stopped);
        proof.ok_or(HeldRefusal::Stop(StopCause::Proof))
    }

    fn detach(&mut self, undone: &Unregistered<'_>) -> Result<(), HeldRefusal> {
        let Place::Stopped(stopped) = self.taken() else {
            return Err(HeldRefusal::Empty);
        };
        stopped.detach(undone).map_err(|kept| {
            self.place = Place::Stopped(kept);
            HeldRefusal::Detach
        })
    }
}

#[cfg(kestrike_lab)]
pub type LabHeldDrive<'l> = HeldDrive<'l, Spdk>;

#[cfg(test)]
#[path = "held_tests.rs"]
pub(crate) mod tests;
