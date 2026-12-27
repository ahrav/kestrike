//! The `io2` start commit's storage takes this `volume_on` form. `the_two_forms_of_the_plan_s_volume_hold_one_function_with_one_signature` checks that its signature matches the one in `volume_form.rs`.

use super::super::cell::shape::Values;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{
    CpuSet, HostShare, IO_UNIT, NodeMask, RecordConfig, RecoveryLimits, Storage, TEST_CLOCK,
    TEST_FEED, VolumeConfig,
};

/// `volume_on` preserves the start commit's test-volume settings while using the caller's `cpus` for recovery helpers.
pub(super) fn volume_on(cpus: CpuSet, payload: usize, units: u64, slots: usize) -> VolumeConfig {
    VolumeConfig {
        raw_bytes: payload + units as usize * IO_UNIT,
        metadata_units: units,
        slot_count: slots,
        alloc_search_words: crate::storage::work_bound((payload / IO_UNIT) as u64, slots, 1),
        read_ops: 2,
        read_commands: 2,
        read_ahead: 0,
        metadata_commands: 1,
        metadata_retries: 2,
        clock: TEST_CLOCK,
        feed: TEST_FEED,
        block_roots: 0,
        reserve_units: 1,
        record: RecordConfig { chunk_len: 8192 },
        nodes: NodeMask::from_nodes(&[0]).expect("node zero fits"),
        maintenance: None,
        recovery: RecoveryLimits {
            cpus,
            helpers: 2,
            jobs: 4,
            input_bytes: 4 * 4096,
            output_bytes: 4 * 4096 * 24,
            adopt: 4,
            io: HostShare {
                bytes: 1 << 40,
                interval: 1,
                owners: 1,
            },
        },
    }
}

pub(super) fn joined(volume: &mut VolumeConfig, values: Values) -> Result<(), String> {
    let _ = (volume, values);
    Ok(())
}

pub(super) fn join_of(storage: &Storage<TestPlatform>) -> u32 {
    let _ = storage;
    0
}
