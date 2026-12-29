use std::path::Path;

use super::inputs::Inputs;
use super::plan::Plan;
use super::recover::{Role, labeled};
use crate::bind::{NvmeBinding, recorded_volumes};
use crate::failover::identity::{DRIVE_DIGITS, Split};
use crate::failover::poll::Holder;
use crate::failover::records::{ShardRecord, VolumeId, VolumeRecord, VolumeState};
use crate::net::ownership::Shard;
use crate::storage::store::{Client, Key, Store, StoreError, WatermarkLog};
use crate::storage::{Head, HeadSlots, Labeled, Platform, Storage};

fn other_layouts(plan: &Plan, volume: &str) -> Vec<String> {
    let ranges = |drive: &str, skip: Option<u8>| -> Vec<String> {
        (2..=Split::MOST)
            .filter(|count| Some(*count) != skip)
            .flat_map(|count| (0..count).filter_map(move |index| Split::new(count, index)))
            .filter_map(|split| split.name(drive))
            .collect()
    };
    match (plan.range(), plan.named(volume)) {
        (Some(_), Some((drive, split))) => {
            let mut names = vec![drive.to_owned()];
            names.extend(ranges(drive, Some(split.count())));
            names
        }
        (None, None) if plan.local() && volume.len() == 4 + DRIVE_DIGITS => ranges(volume, None),
        _ => Vec::new(),
    }
}

fn read_volume<S: Store, L: WatermarkLog>(
    client: &mut Client<S, L>,
    name: &str,
) -> Result<Option<VolumeRecord>, String> {
    let id = VolumeId::new(name).ok_or_else(|| format!("{name} is no volume name"))?;
    match client.read::<VolumeRecord>(Key::Volume(id)) {
        Ok(read) => Ok(Some(read.into_value())),
        Err(StoreError::Absent) => Ok(None),
        Err(error) => Err(format!(
            "the read of the volume record of {name} failed: {error:?}"
        )),
    }
}

fn shown_alone(plan: &Plan, state: &Path, own: &str) -> bool {
    let root = match plan.range() {
        Some(_) => state.parent(),
        None => Some(state),
    };
    let Some(Ok(volumes)) = root.map(recorded_volumes) else {
        return false;
    };
    let own_split = plan.named(own).map(|(drive, split)| (drive, split.count()));
    let same = |name: &String| {
        let split = Split::of(name).map(|(drive, split)| (drive, split.count()));
        name == own || (split.is_some() && split == own_split)
    };
    volumes.iter().any(|name| name == own) && volumes.iter().all(same)
}

pub(crate) fn one_layout<S: Store, L: WatermarkLog>(
    plan: &Plan,
    client: &mut Client<S, L>,
    (role, state): (Role, &Path),
    volume: &VolumeRecord,
) -> Result<(), String> {
    if role != Role::Fresh && shown_alone(plan, state, volume.volume.as_str()) {
        return Ok(());
    }
    for name in other_layouts(plan, volume.volume.as_str()) {
        let live = |state| {
            matches!(
                state,
                VolumeState::Provisioning | VolumeState::Fresh | VolumeState::Active
            )
        };
        match read_volume(client, &name)? {
            Some(record) if live(record.state) => {
                return Err(format!(
                    "the drive is live under another layout: the volume record of {name} is {:?}",
                    record.state
                ));
            }
            Some(_) | None => {}
        }
    }
    Ok(())
}

pub fn vet<S: Store, L: WatermarkLog>(
    plan: &Plan,
    client: &mut Client<S, L>,
    start: (Role, &Path),
    volume: &VolumeRecord,
    shard: &ShardRecord,
) -> Result<(), String> {
    plan.vet(volume, shard)?;
    one_layout(plan, client, start, volume)
}

pub fn head<S: Store, L: WatermarkLog>(
    plan: &Plan,
    client: &mut Client<S, L>,
    volume: &str,
    slots: HeadSlots,
) -> Result<Option<Head>, String> {
    let named = plan.named(volume);
    let (Some(range), Some((drive, _))) = (plan.range().filter(|range| range.index() > 0), named)
    else {
        return Ok(None);
    };
    let first = Split::new(range.count(), 0).and_then(|first| first.name(drive));
    let Some(first) = first else {
        return Ok(None);
    };
    let headed = |first| Ok(Some(Head { slots, first }));
    let shard = match read_volume(client, &first)? {
        Some(record) if matches!(record.state, VolumeState::Retired | VolumeState::Deleted) => {
            return Ok(None);
        }
        Some(VolumeRecord {
            shard: Some(shard), ..
        }) => shard,
        Some(_) | None => return headed(Labeled::Unlabeled),
    };
    let record = match client.read::<ShardRecord>(Key::Shard(shard)) {
        Ok(read) => read.into_value(),
        Err(StoreError::Absent) => return headed(Labeled::Unlabeled),
        Err(error) => {
            return Err(format!(
                "the read of the shard record of {first} failed: {error:?}"
            ));
        }
    };
    if record.active.as_str() != first {
        return Ok(None);
    }
    headed(labeled(&record))
}

pub fn inputs<P: Platform, S: Store, L: WatermarkLog>(
    plan: &Plan,
    client: &mut Client<S, L>,
    (shard, holder): (Shard, Holder),
    (storage, mapped): (&Storage<P>, &NvmeBinding),
    slots: HeadSlots,
) -> Result<Option<Inputs>, String> {
    let later = plan.range().is_some_and(|range| range.index() > 0);
    if later && !matches!(slots, HeadSlots::Roots(..) | HeadSlots::Own) {
        return Err(format!(
            "{} starts behind the roots of its drive's first range, and the drive's first two root slots read \
             {slots:?}",
            mapped.volume
        ));
    }
    let head = head(plan, client, &mapped.volume, slots)?;
    let inputs = plan.unheaded(shard, holder, (storage, Some(mapped)));
    Ok(inputs.map(|inputs| head.map_or(inputs, |head| inputs.headed(head))))
}

#[cfg(test)]
#[path = "ranges_tests.rs"]
pub(crate) mod tests;
