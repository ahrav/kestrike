//! `Device` lets an instance read and write a volume only while the zone double's listing of that volume shows the
//! instance attached. The case drives shard 1's `Replace` step from the loss of its active volume to the flip.

use std::collections::BTreeSet;

use crate::failover::attachments::InstanceId;
use crate::failover::records::VolumeId;
use crate::failover::report::VolumeEntry;
use crate::failover::serving::State as Serving;

use super::actuate::Cell;
use super::directory::instance;
use super::observe::entry;
use super::replace::{flipped, lost_zone};

const TICKS: usize = 400;

const HORIZON: usize = 60;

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

fn serving_tick(cell: &mut Cell, served: u64) {
    let record = cell.shard(1);
    let name = record.active;
    let owned = VolumeEntry {
        serving: Some(Serving::Serving),
        served: Some(served),
        ..entry(name.as_str(), 1, record.generation.get(), record.attempts)
    };
    let survey = cell.survey_of(|number| match number == record.owner.get() {
        true => vec![owned],
        false => Vec::new(),
    });
    cell.actuate(&survey);
    cell.after_actuate();
}

#[test]
fn a_contested_loss_flips_only_behind_the_detach_while_the_owner_reports_the_shard_served() {
    let (mut cell, lost) = lost_zone();
    let displaced = lost.active;
    let owner = instance(lost.owner.get());
    let mut device = Device::default();
    let (mut served, mut ticks) = (0, 0);
    let mut listed = lists(&cell, displaced, owner);
    while ticks < TICKS && !flipped(&cell, &lost) {
        listed = lists(&cell, displaced, owner);
        served += u64::from(device.write(&cell, displaced, owner, served));
        serving_tick(&mut cell, served);
        ticks += 1;
    }
    assert!(flipped(&cell, &lost), "no flip within {TICKS} ticks");
    assert!(served > 0, "the owner served the shard ahead of the flip");
    assert!(
        !listed && !lists(&cell, displaced, owner),
        "the flip committed beside the owner's served report while the listing showed the owner"
    );
    assert!(
        !device.write(&cell, displaced, owner, u64::MAX),
        "the displaced owner's write lands after the flip's commit"
    );
    cell.clean();
}

#[test]
fn a_listed_loss_leaves_the_displaced_owner_no_read_of_the_retired_volume_to_the_horizon() {
    use crate::failover::records::VolumeState;
    let (mut cell, lost) = lost_zone();
    let displaced = lost.active;
    let owner = instance(lost.owner.get());
    let mut device = Device::default();
    assert!(device.write(&cell, displaced, owner, 1), "the owner writes");
    let mut ticks = 0;
    while ticks < TICKS && !flipped(&cell, &lost) {
        cell.tick();
        ticks += 1;
    }
    assert!(flipped(&cell, &lost), "no flip within {TICKS} ticks");
    for horizon in 0..HORIZON {
        assert_eq!(
            device.read(&cell, displaced, owner, 1),
            None,
            "the displaced owner reads the retired volume {horizon} ticks behind the flip"
        );
        cell.tick();
    }
    let retired = super::replace::record_of(&cell, displaced).state;
    assert_eq!(retired, VolumeState::Retired);
    cell.clean();
}

#[test]
fn a_same_host_flip_ends_the_old_tenure_s_access_and_keeps_the_new_one_s() {
    let (mut cell, lost) = lost_zone();
    let displaced = lost.active;
    let owner = instance(lost.owner.get());
    let mut device = Device::default();
    let mut ticks = 0;
    while ticks < TICKS && !flipped(&cell, &lost) {
        cell.tick();
        ticks += 1;
    }
    assert!(flipped(&cell, &lost), "no flip within {TICKS} ticks");
    let now = cell.shard(1);
    assert_eq!(
        now.owner, lost.owner,
        "the replacement stands on the owner's own host"
    );
    assert!(
        device.write(&cell, now.active, owner, 2),
        "the new tenure's write on the replacement lands"
    );
    assert!(
        !device.write(&cell, displaced, owner, 3),
        "the old tenure's write on the displaced volume lands on the shared instance"
    );
    assert_eq!(device.read(&cell, now.active, owner, 2), Some(true));
    cell.clean();
}
