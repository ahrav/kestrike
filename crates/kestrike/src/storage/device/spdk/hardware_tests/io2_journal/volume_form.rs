//! The baseline executor's overlay installs `volume_form.start.rs` as `volume_form.rs` in the start commit's tree.

use crate::storage::{CpuSet, VolumeConfig};

/// `volume_on` keeps the storage's test-volume settings and uses `cpus` for the recovery helpers.
pub(super) fn volume_on(cpus: CpuSet, payload: usize, units: u64, slots: usize) -> VolumeConfig {
    crate::storage::test_volume_on(cpus, payload, units, slots)
}
