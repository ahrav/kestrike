use super::cell::binding::watermarks;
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
) -> Result<Watermarked, String> {
    let (_, planned, index) = shape.plan(warm)?;
    let refused = |error: ConfigError| format!("storage config: {error:?}");
    // Under `O9F_SPARE_KEYS` the free-slot mark is the product's: the slots that the keys do not take (`host/plan.rs`, `watermarked`).
    let spare = std::env::var("O9F_SPARE_KEYS")
        .ok()
        .or_else(|| Some("50000".to_owned()));
    let spare = spare.and_then(|text| text.parse::<usize>().ok());
    let min_free_slots = spare.map_or(MIN_FREE_SLOTS, |spare| spare + MIN_FREE_SLOTS);
    let marks = |low_units| watermarks(low_units, min_free_slots, retired_units);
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
