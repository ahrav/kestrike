//! The three calls whose form differs between the trees the module is built in, in the form of the start commit.
//! The lay copies this file over `host_form.rs`, which holds the same functions in the measured tree's form.

use std::io::Write;
use std::thread::Scope;

use crate::failover::poll::Holder;
use crate::failover::report::RecoveryStatus;
use crate::host::link::{Run, StatusCell};
use crate::host::serve::Handover;
use crate::host::{HostGate, Lane};
use crate::net::ownership::Shard;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::store::{Client, Store, WatermarkLog};
use crate::storage::{
    CpuSet, HostShare, IO_UNIT, NodeMask, RecordConfig, RecoveryLimits, Storage, TEST_CLOCK,
    TEST_FEED, VolumeConfig, work_bound,
};

/// Starts the store lane in `scope` over `client`, which [`Lane::start`] takes by value here. A failed start drops
/// the client.
pub(super) fn lane<'scope, 'env, S, L>(
    gate: &HostGate,
    scope: &'scope Scope<'scope, 'env>,
    client: Client<S, L>,
    storage: &'scope Storage<TestPlatform>,
    cpus: CpuSet,
) -> std::io::Result<Lane<'scope, S, L, TestPlatform>>
where
    S: Store + Send + 'scope,
    L: WatermarkLog + Send + 'scope,
{
    Lane::start(gate, scope, client, storage, cpus)
}

/// The storage's test volume with `cpus` for its recovery helpers. The start commit's `test_volume_with` reads the
/// calling thread's affinity and takes no set of its caller's, so this holds that function's values.
pub(super) fn volume_on(cpus: CpuSet, payload: usize, units: u64, slots: usize) -> VolumeConfig {
    VolumeConfig {
        raw_bytes: payload + units as usize * IO_UNIT,
        metadata_units: units,
        slot_count: slots,
        alloc_search_words: work_bound((payload / IO_UNIT) as u64, slots, 1),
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

/// The hand-over of a bring-up's final status, in one try. This [`Handover`] holds no sink, so `sink` is unused.
pub(super) fn handover<'w>(
    (holder, shard, run): (Holder, Shard, Run),
    (status, sink): (&'w StatusCell, &'w mut dyn Write),
    recovery: RecoveryStatus,
) -> Handover<'w> {
    let _ = sink;
    Handover {
        holder,
        shard,
        run,
        status,
        recovery,
        tries: 1,
    }
}
