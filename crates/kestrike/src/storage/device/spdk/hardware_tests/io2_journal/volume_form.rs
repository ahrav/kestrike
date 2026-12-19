//! The baseline executor's overlay installs `volume_form.start.rs` as `volume_form.rs` in the start commit's tree.

use super::super::cell::shape::Values;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{CpuSet, Storage, VolumeConfig};

/// `volume_on` keeps the storage's test-volume settings and uses `cpus` for the recovery helpers.
pub(super) fn volume_on(cpus: CpuSet, payload: usize, units: u64, slots: usize) -> VolumeConfig {
    crate::storage::test_volume_on(cpus, payload, units, slots)
}

pub(super) fn joined(volume: &mut VolumeConfig, values: Values) -> Result<(), String> {
    super::super::cell::binding::joined(volume, values.write_join)
}

pub(super) fn join_of(storage: &Storage<TestPlatform>) -> u32 {
    storage.write_join
}
