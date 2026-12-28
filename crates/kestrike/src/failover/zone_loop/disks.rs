//! [`pick`] selects a listed disk for a replacement receipt.
//!
//! - DISK-PICK considers unpicked disks in `record.reach`, ordered by ascending volume within each group, with disks
//!   on `record.owner` last. A disk whose record `left_by_create` accepts wins on any host. Next is the first disk
//!   with no record whose units hold the layout and which `takes` admits.
//! - UNREAD-DISK: an `Issued` receipt's create may have written an unread record, so an unread record at `Issued`
//!   yields [`NoDisk::Unread`] before a disk with no record is considered.

use std::collections::{BTreeMap, BTreeSet};

use crate::failover::loss::{Phase, Receipt};
use crate::failover::records::{
    Host, Layout, Reach, ShardRecord, VolumeId, VolumeRecord, VolumeState,
};
use crate::failover::zone_loop::ZoneLoop;
use crate::failover::zone_loop::directory::{Directory, DiskEntry, ReconcilerProjection};
use crate::failover::zone_loop::observe::{Source, ZoneView, present};
use crate::failover::zone_loop::plan::pending;
use crate::failover::zone_loop::sources::VolumeSource;
use crate::failover::zone_loop::status::Blocker;
use crate::net::ownership::Shard;
use crate::storage::PAYLOAD_UNIT_MIN;
use crate::storage::store::{Key, Store, StoreError, WatermarkLog};

/// `Ok(None)` marks a disk with no record.
pub type DiskRecords = BTreeMap<VolumeId, Result<Option<VolumeRecord>, Source>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoDisk {
    /// The first unread disk in the order of DISK-PICK.
    Unread(VolumeId),
    Unfit {
        /// The fewest units of a disk that holds the receipt's layout.
        needed: u64,
        /// The units of the largest disk with no record, on any host.
        largest: Option<u64>,
    },
    /// The host of the volume's attach event lives at another instance than the event binds.
    Rebound(Host),
    Unlisted(VolumeId),
    Small {
        volume: VolumeId,
        needed: u64,
        units: u64,
    },
    Draining(Host),
    Era(Host),
    Elsewhere(VolumeId),
    Failed(VolumeId),
    Unsurveyed,
    /// Other replacements hold every unit of `replacements_inflight_max`.
    Unit,
}

impl NoDisk {
    pub(super) fn small(volume: VolumeId, layout: Layout, units: u64) -> Self {
        Self::Small {
            volume,
            needed: needed(layout),
            units,
        }
    }

    pub(super) fn blocker(self) -> Option<Blocker> {
        match self {
            Self::Unread(_) => Some(Blocker::StoreUnavailable),
            Self::Unfit { .. }
            | Self::Unlisted(_)
            | Self::Small { .. }
            | Self::Era(_)
            | Self::Draining(_)
            | Self::Elsewhere(_)
            | Self::Failed(_) => Some(Blocker::NoEligibleHost),
            Self::Rebound(_) => Some(Blocker::OwnerNotReady),
            Self::Unsurveyed => Some(Blocker::ControlPlaneUnavailable),
            Self::Unit => None,
        }
    }
}

fn needed(layout: Layout) -> u64 {
    layout.units.saturating_add(PAYLOAD_UNIT_MIN)
}

pub(super) fn left_by_create(held: &VolumeRecord, shard: Shard, layout: Layout) -> bool {
    held.state == VolumeState::Provisioning
        && held.shard == Some(shard)
        && held.layout == layout
        && held.events.is_empty()
}

/// Applies DISK-PICK to `listed`, which is ascending by volume. A disk absent from `read` counts as unread.
///
/// # Errors
///
/// [`NoDisk::Unread`] under UNREAD-DISK, and at `Open` when a record is unread and no other disk fits; otherwise
/// [`NoDisk::Unfit`].
pub fn pick(
    listed: &[DiskEntry],
    read: &DiskRecords,
    (record, receipt): (&ShardRecord, &Receipt),
    picked: &BTreeSet<VolumeId>,
    takes: impl Fn(&DiskEntry) -> bool,
) -> Result<DiskEntry, NoDisk> {
    let ours = |disk: &&DiskEntry| disk.reach == record.reach && !picked.contains(&disk.volume);
    let (owners, others): (Vec<&DiskEntry>, Vec<&DiskEntry>) =
        (listed.iter().filter(ours)).partition(|disk| disk.host == record.owner);
    let (mut unread, mut free) = (None, Vec::new());
    for disk in others.into_iter().chain(owners) {
        match read.get(&disk.volume) {
            Some(Ok(None)) => free.push(disk),
            Some(Ok(Some(held))) if left_by_create(held, record.shard, receipt.layout) => {
                return Ok(*disk);
            }
            Some(Ok(Some(_))) => {}
            Some(Err(_)) | None => unread = unread.or(Some(disk.volume)),
        }
    }
    let largest = free.iter().map(|disk| disk.units).max();
    let unfit = NoDisk::Unfit {
        needed: needed(receipt.layout),
        largest,
    };
    let answer = unread.map_or(unfit, NoDisk::Unread);
    if unread.is_some() && receipt.phase == Phase::Issued {
        return Err(answer);
    }
    let holds = |disk: &DiskEntry| receipt.layout.check_created_on(disk.units).is_ok();
    let fits = |disk: &&DiskEntry| holds(disk) && takes(disk);
    free.into_iter().find(fits).copied().ok_or(answer)
}

impl<S: Store, L: WatermarkLog> ZoneLoop<S, L> {
    /// `disk_records` issues one volume-record read per listed disk and continues after each read error.
    pub fn disk_records(
        &mut self,
        directory: &Directory<ReconcilerProjection>,
        sources: &mut impl VolumeSource,
    ) -> DiskRecords {
        let mut records = DiskRecords::new();
        for disk in directory.disks() {
            self.clocked(sources);
            let read = self.read::<VolumeRecord>(Key::Volume(disk.volume));
            records.insert(disk.volume, present(read));
        }
        records
    }

    pub(super) fn sweep(&mut self, view: &ZoneView, actives: BTreeMap<Shard, VolumeId>) {
        let mut swept = true;
        for (&volume, read) in &view.disks {
            let held = match read {
                Ok(Some(held)) if held.state < VolumeState::Retired => held,
                Ok(_) | Err(Source::Store(StoreError::Codec(_))) => continue,
                Err(_) => {
                    swept = false;
                    continue;
                }
            };
            let named = held.shard.and_then(|shard| {
                let found = view.shards.iter().find(|found| found.shard == shard)?;
                Some((shard, found))
            });
            let Some((shard, found)) = named else {
                continue;
            };
            let records = match &found.records {
                Ok(Some(records)) if records.record.reach != Reach::Shared => records,
                Ok(_) => continue,
                Err(_) => {
                    swept = false;
                    continue;
                }
            };
            let taken = pending(records).is_some_and(|receipt| match receipt.phase {
                Phase::Created(made) => made == volume,
                Phase::Open | Phase::Issued => left_by_create(held, shard, receipt.layout),
            });
            if records.record.active != volume && !taken {
                self.displaced.entry((shard, volume)).or_insert(None);
            }
        }
        if swept {
            self.swept.get_or_insert_default().extend(actives);
        }
    }
}
