use super::plan::Plan;
use super::recover::Role;
use crate::failover::identity::{DRIVE_DIGITS, Split};
use crate::failover::records::{ShardRecord, VolumeId, VolumeRecord, VolumeState};
use crate::storage::FormatId;
use crate::storage::store::{Client, Key, Store, StoreError, WatermarkLog};

pub fn other_layouts(plan: &Plan, volume: &str) -> Vec<String> {
    let ranges = |drive: &str, skip: Option<u8>| -> Vec<String> {
        (2..=4u8)
            .filter(|count| Some(*count) != skip)
            .flat_map(|count| (0..count).filter_map(move |index| Split::new(count, index)))
            .filter_map(|split| split.name(drive))
            .collect()
    };
    match (plan.range(), Split::of(volume)) {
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

pub fn first_start<S: Store, L: WatermarkLog>(
    plan: &Plan,
    client: &mut Client<S, L>,
    role: Role,
    volume: &VolumeRecord,
) -> Result<(), String> {
    if role != Role::Fresh {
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

pub fn first_range<S: Store, L: WatermarkLog>(
    plan: &Plan,
    client: &mut Client<S, L>,
    volume: &str,
) -> Result<Option<FormatId>, String> {
    let named = Split::of(volume);
    let (Some(range), Some((drive, _))) = (plan.range().filter(|range| range.index() > 0), named)
    else {
        return Ok(None);
    };
    let first = Split::new(range.count(), 0).and_then(|first| first.name(drive));
    let Some(first) = first else {
        return Ok(None);
    };
    let Some(shard) = read_volume(client, &first)?.and_then(|record| record.shard) else {
        return Ok(None);
    };
    let record = match client.read::<ShardRecord>(Key::Shard(shard)) {
        Ok(read) => read.into_value(),
        Err(StoreError::Absent) => return Ok(None),
        Err(error) => {
            return Err(format!(
                "the read of the shard record of {first} failed: {error:?}"
            ));
        }
    };
    Ok((record.active.as_str() == first)
        .then_some(record.label)
        .flatten()
        .map(|label| label.id))
}

#[cfg(test)]
#[path = "ranges_tests.rs"]
mod tests;
