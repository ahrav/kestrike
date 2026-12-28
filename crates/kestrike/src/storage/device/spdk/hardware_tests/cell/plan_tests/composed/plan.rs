use super::cell::binding::{self, OwnerTurn, watermarks};
use super::cell::owner::Shape;
use crate::index::ValidatedIndex;
use crate::storage::{ConfigError, StorageConfig, ValidatedConfig};

const MIN_FREE_SLOTS: usize = 1;

/// `low_units` holds the placeable ceiling and then the structural floor. `config` holds the floor.
pub(super) struct Watermarked {
    pub(super) config: ValidatedConfig,
    pub(super) index: ValidatedIndex,
    pub(super) low_units: [u64; 2],
}

pub(super) fn restated(planned: &ValidatedConfig) -> StorageConfig {
    StorageConfig {
        page_size: planned.page_size(),
        engine_budget: planned.engine_budget().limit(),
        body_cap: planned.body_cap(),
        metadata_cap: Some(planned.metadata_cap()),
        lease_limit: planned.lease_limit(),
        object_rights: planned.object_rights(),
        reader_limit: planned.reader_limit(),
        volume: *planned.volume(),
    }
}

/// `watermarked` validates `low_units` at the placeable ceiling and at the structural floor for `shape.concurrency`. It reuses the validated index from `shape.plan(warm)`.
///
/// # Errors
///
/// `watermarked` propagates `shape.plan` errors unchanged and formats errors from `validate` and `structural_floor` as `storage config: {error:?}`.
pub(super) fn watermarked(
    shape: &Shape,
    warm: bool,
    retired_units: u64,
    spare_slots: usize,
) -> Result<Watermarked, String> {
    let (_, planned, index) = shape.plan(warm)?;
    let refused = |error: ConfigError| format!("storage config: {error:?}");
    let free_slots = MIN_FREE_SLOTS.saturating_add(spare_slots);
    let marks = |low_units| watermarks(low_units, free_slots, retired_units);
    let mut config = restated(&planned);
    let ceiling = planned.placeable_ceiling();
    config.volume.maintenance = Some(marks(ceiling));
    let at_ceiling = config.validate().map_err(refused)?;
    let floor = at_ceiling
        .structural_floor(shape.concurrency)
        .map_err(refused)?;
    config.volume.maintenance = Some(marks(floor));
    Ok(Watermarked {
        config: config.validate().map_err(refused)?,
        index,
        low_units: [ceiling, floor],
    })
}

/// `planned` validates the planned owner's watermarks for `turn.puts` PUTs, `turn.requests` request slots and the keys of `shape` less `spare_slots`, the slots a phase of fills adds to them, and returns their members as the record states them. The plan keeps free each slot those keys do not take: `spare_slots` and one more. `low_units` holds the placeable ceiling and then the plan's low mark.
///
/// # Errors
///
/// `planned` propagates `shape.plan` errors and the plan's refusal of the watermarks unchanged, and refuses `spare_slots` above the shape's keys.
pub(super) fn planned(
    shape: &Shape,
    warm: bool,
    turn: &OwnerTurn,
    spare_slots: usize,
) -> Result<(Watermarked, serde_json::Value), String> {
    let (_, planned, index) = shape.plan(warm)?;
    let keys = usize::try_from(shape.keys).map_err(|_| "keys: past usize")?;
    let keys = (keys.checked_sub(spare_slots)).ok_or("keys: fewer than the spare slots")?;
    let marked = (turn.requests, turn.puts);
    let (config, stated) = binding::plan_marked(restated(&planned), keys, marked)?;
    let low = config
        .volume()
        .maintenance
        .map_or(0, |marks| marks.low_units);
    let low_units = [planned.placeable_ceiling(), low];
    Ok((
        Watermarked {
            config,
            index,
            low_units,
        },
        stated,
    ))
}

/// `marked` returns [`planned`] under the planned turn and [`watermarked`] under the cell's.
pub(super) fn marked(
    shape: &Shape,
    warm: bool,
    (retired_units, spare_slots): (u64, usize),
    turn: Option<&OwnerTurn>,
) -> Result<Watermarked, String> {
    match turn {
        None => watermarked(shape, warm, retired_units, spare_slots),
        Some(turn) => planned(shape, warm, turn, spare_slots).map(|(planned, _)| planned),
    }
}
