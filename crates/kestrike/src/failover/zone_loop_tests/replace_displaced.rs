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

/// The named spare shares the displaced owner's host, and that host is lost once the fence's first detach went out.
/// After the host loss, each `Replace` step reports `Alarm(Reason::Fence)` until `Replace` abandons the named spare.
/// The receipt's second attempt names a spare on a live host, and its flip lands a tick and two settle periods or
/// more behind that naming.
#[test]
fn a_listed_loss_whose_spare_s_host_is_lost_behind_the_fence_s_detach_flips_its_next_attempt_on_a_live_host()
 {
    use super::replace::{named, receipt, record_of};
    use super::turns::replace_of;
    use super::world::Event;
    use crate::failover::loss::Phase;
    use crate::failover::records::VolumeState;
    use crate::failover::zone_loop::actuate::{Reason, Verdict};
    use crate::failover::zone_loop::replace::Replaced;
    let (mut cell, lost) = lost_zone();
    let displaced = lost.active;
    let owner = instance(lost.owner.get());
    let mut device = Device::default();
    assert!(device.write(&cell, displaced, owner, 1), "the owner writes");
    let spare = named(&mut cell);
    let host = cell.shard(1).spare.map(|(_, host)| host).unwrap();
    let mut ticks = 0;
    loop {
        let (_, outcomes) = cell.tick();
        let replaced = replace_of(&outcomes, 1).and_then(|outcome| outcome.replaced);
        if matches!(replaced, Some(Replaced::Fenced(_))) {
            break;
        }
        ticks += 1;
        assert!(ticks < TICKS, "no fence detach within {TICKS} ticks");
    }
    cell.lose(host.get());
    let config = cell.bounds.config();
    let (tick_us, settle_us) = (config.tick_us, config.detach_settle_us);
    let mut steps = Vec::new();
    while steps.len() < TICKS && !flipped(&cell, &lost) {
        let (at, from) = (cell.now_us, cell.fixture.world.events().len());
        let (_, outcomes) = cell.tick();
        let step = replace_of(&outcomes, 1).expect("the Replace step");
        steps.push((at, from, step.verdict, step.replaced));
    }
    assert!(flipped(&cell, &lost), "no flip within {TICKS} ticks");
    let abandon = (steps.iter())
        .position(|step| step.3 == Some(Replaced::Abandoned))
        .expect("the abandon");
    let fence = Verdict::Alarm(Reason::Fence);
    assert!(abandon > 0 && steps[..abandon].iter().all(|step| step.2 == fence));
    let effects: Vec<_> = steps[abandon..abandon + 5]
        .iter()
        .map(|step| step.3)
        .collect();
    assert!(
        matches!(
            effects[..],
            [
                Some(Replaced::Abandoned),
                Some(Replaced::Created(Ok(()))),
                Some(Replaced::Recorded),
                Some(Replaced::Requested(_)),
                Some(Replaced::Named),
            ]
        ),
        "{effects:?}"
    );
    let (flip_at, ..) = *steps.last().unwrap();
    let (named_at, ..) = steps[abandon + 4];
    let waits = &steps[abandon + 5..steps.len() - 1];
    assert!(
        waits
            .iter()
            .all(|step| step.2 == Verdict::Wait(Reason::Settling))
    );
    assert_eq!(steps.last().unwrap().3, Some(Replaced::Flipped));
    assert!(
        flip_at >= named_at + 2 * tick_us + 2 * settle_us,
        "{flip_at} {named_at}"
    );
    let events = cell.fixture.world.events();
    let behind = events[steps[abandon].1..].iter();
    let detached =
        behind.filter(|event| matches!(event, Event::Detach(volume, _) if *volume == displaced));
    assert_eq!(
        detached.count(),
        0,
        "a detach of the displaced volume went out behind the abandon"
    );
    let now = cell.shard(1);
    assert!(now.active != spare && now.owner != host, "{now:?}");
    let next = receipt(&cell, 1).unwrap();
    assert_eq!((next.attempt, next.phase), (2, Phase::Created(now.active)));
    assert_eq!(record_of(&cell, spare).state, VolumeState::Retired);
    assert_eq!(cell.store().0.borrow().flips, [lost.generation.get()]);
    assert!(
        !device.write(&cell, displaced, owner, 2),
        "the displaced owner's write lands after the flip's commit"
    );
    let serving = instance(now.owner.get());
    assert!(
        device.write(&cell, now.active, serving, 3),
        "the new owner's write lands"
    );
    cell.clean();
}
