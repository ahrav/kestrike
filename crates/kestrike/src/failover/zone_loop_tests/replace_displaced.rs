//! `Device` lets an instance read and write a volume only while the zone double's listing of that volume shows the
//! instance attached. The case drives shard 1's `Replace` step from the loss of its active volume to the flip.

use std::collections::BTreeSet;

use crate::failover::attachments::InstanceId;
use crate::failover::records::VolumeId;

use super::actuate::Cell;
use super::directory::instance;
use super::replace::{flipped, lost_zone};

const TICKS: usize = 400;

#[derive(Default)]
struct Device {
    written: BTreeSet<(VolumeId, u64)>,
}

fn lists(cell: &Cell, volume: VolumeId, instance: InstanceId) -> bool {
    let rows = cell.fixture.world.volumes.iter();
    let mut rows = rows.filter(|row| row.volume == volume);
    rows.any(|row| row.attachments.iter().any(|id| id == instance.as_str()))
}

impl Device {
    fn write(&mut self, cell: &Cell, volume: VolumeId, instance: InstanceId, key: u64) -> bool {
        let lands = lists(cell, volume, instance);
        if lands {
            self.written.insert((volume, key));
        }
        lands
    }

    /// `None` denotes a refused read; `Some(false)` denotes an unwritten key.
    fn read(&self, cell: &Cell, volume: VolumeId, instance: InstanceId, key: u64) -> Option<bool> {
        let held = self.written.contains(&(volume, key));
        lists(cell, volume, instance).then_some(held)
    }
}

#[test]
fn a_loss_flip_ends_the_displaced_owner_s_reads_and_writes_at_its_commit() {
    let (mut cell, lost) = lost_zone();
    let displaced = lost.active;
    let owner = instance(lost.owner.get());
    let mut device = Device::default();
    assert!(device.write(&cell, displaced, owner, 5), "the owner writes");
    assert_eq!(device.read(&cell, displaced, owner, 5), Some(true));
    let mut listed = lists(&cell, displaced, owner);
    let mut ticks = 0;
    while ticks < TICKS && !flipped(&cell, &lost) {
        listed = lists(&cell, displaced, owner);
        cell.tick();
        ticks += 1;
    }
    assert!(flipped(&cell, &lost), "no flip within {TICKS} ticks");
    assert!(
        !listed && !lists(&cell, displaced, owner),
        "the flip committed while the listing showed the displaced owner"
    );
    assert!(
        !device.write(&cell, displaced, owner, 6),
        "the displaced owner's write lands after the flip's commit"
    );
    assert_eq!(
        device.read(&cell, displaced, owner, 5),
        None,
        "the displaced owner's read returns after the flip's commit"
    );
    assert_ne!(cell.shard(1).active, displaced);
    cell.clean();
}
