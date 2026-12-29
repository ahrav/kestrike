//! The thirteen calls whose form differs between the two trees that the module is built in, in the start commit's form.
//! The lay copies this file over `host_form.rs`, which holds the same functions in the measured tree's form.

use std::io::Write;
use std::ops::Range;
use std::thread::Scope;

use super::super::cell::ops::Outcome;
use super::super::cell::owner::Shape;
use super::super::cell::shape::Values;
use super::client::PACKET_LEN;
use super::sizing::{Asked, Host};
use crate::failover::poll::Holder;
use crate::failover::report::RecoveryStatus;
use crate::host::link::{Run, StatusCell};
use crate::host::serve::{Attachment, Endpoint, Handover};
use crate::host::{Duties, HostGate, Lane};
use crate::net::owner_tests::OWNER;
use crate::net::ownership::Shard;
use crate::net::{Datagrams, FragmentGeometry, Keys, Kind, OwnerConfig, PacketPool, RequestId};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::store::{Client, Store, WatermarkLog};
use crate::storage::{
    BufferConfig, CpuSet, HostShare, IO_UNIT, NodeMask, PhysicalClock, PoolKind, PoolSpec,
    RecordConfig, RecoveryLimits, Storage, TEST_CLOCK, TEST_FEED, TickConfig, VolumeConfig,
    VolumeWatermarks, work_bound,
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

/// The host's side of a plan for `shape`: the shape under its own record, and the pools of that record beside a packet
/// pool of a window for each PUT and a batch, which this owner copies out of the packets. This tree has no owner that
/// starts, so nothing here plans from a rate, and `asked` is unused.
pub(super) fn host(shape: &Shape, asked: &Asked) -> Result<Host, String> {
    let _ = asked;
    let recorded = shape.pools()?;
    let packets = PoolSpec {
        kind: PoolKind::PacketReceive,
        count: shape.concurrency * OWNER.put.window + OWNER.batch,
        buffer_len: PACKET_LEN,
    };
    let pools = PoolKind::ALL.map(|kind| recorded.pool(kind)).into_iter();
    let pools = pools.filter(|pool| pool.count > 0).chain([packets]);
    let config = BufferConfig {
        hugepage: recorded.hugepage(),
        nodes: NodeMask::from_nodes(&[0]).ok_or("arena: node 0")?,
        pools: &pools.collect::<Vec<_>>(),
    };
    let arena = config.validate();
    Ok(Host {
        shape: shape.clone(),
        arena: arena.map_err(|error| format!("arena config: {error:?}"))?,
    })
}

/// The storage's test volume with `cpus` for its recovery helpers. The start commit's `test_volume_with` reads the
/// calling thread's affinity and takes no set of its caller's, so this holds that function's values. This volume has no
/// write rule of `values`.
pub(super) fn volume_on(
    cpus: CpuSet,
    payload: usize,
    units: u64,
    slots: usize,
    values: &Values,
) -> VolumeConfig {
    let _ = values;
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

/// The shape of the first argument of [`recover`](crate::host::recover()) and of [`bring_up`](crate::host::bring_up())
/// for the gate type `G` that its user names: a borrow of the gate alone.
pub(super) type Gated<'g, G> = &'g G;

/// The gate alone, which is all that these calls take. The measured tree's form hands beside it the constant reading of
/// the initial time namespace, so the tenure holds its process to no time namespace on either tree: a caller that runs
/// on a host and needs the product's check makes it itself, as that tree's gated owner's command does.
pub(super) fn gated(gate: &HostGate) -> Gated<'_, HostGate> {
    gate
}

/// The volume's watermarks, with one free slot kept.
pub(super) fn watermarks(low_units: u64, retired_units: u64) -> VolumeWatermarks {
    VolumeWatermarks {
        low_units,
        min_free_slots: 1,
        retired_units,
    }
}

/// Asks nothing of the duties: they start a pass at each time ceiling of the policy, over an unchanged tenure too.
pub(super) fn owe<S: Store, L: WatermarkLog>(duties: &mut Duties<'_, S, L, TestPlatform>) {
    let _ = duties;
}

/// The storage side of the attach. This [`Attachment`] holds no grant of the host.
pub(super) fn attachment(
    storage: &Storage<TestPlatform>,
    clock: Box<dyn PhysicalClock>,
    depth: u16,
    tick: TickConfig,
) -> Attachment<'_, TestPlatform> {
    Attachment {
        storage,
        clock,
        depth,
        tick,
    }
}

/// The network side of the owner. This [`Endpoint`] names no CPU for the checks of a body: the owner makes them on its own
/// thread.
pub(super) fn endpoint<'k, 'm, 'a, T>(
    (config, keys): (OwnerConfig, Keys<'k>),
    transport: T,
    receive: &'m PacketPool<'a>,
) -> Endpoint<'k, 'm, 'a, T> {
    Endpoint {
        config,
        keys,
        transport,
        receive,
    }
}

/// The bytes of fragment `index` of a fill of `len` bytes, none behind the last one. This wire has one cut, which the
/// product's [`FragmentGeometry`] gives, so the client is not asked.
pub(super) fn fragment<'m, T: Datagrams<'m>>(
    client: &crate::net::Client<'m, T>,
    fill: RequestId,
    index: u32,
    len: usize,
) -> Option<Range<usize>> {
    let _ = (client, fill);
    let total = len as u64;
    let held = u64::from(index) < FragmentGeometry::fragments(total);
    let range = held.then(|| FragmentGeometry::fragment(index, total))?;
    Some(range.start as usize..range.end as usize)
}

/// The kind of the frame that ends a get which hits: this owner sends it behind the object's last DATA frame.
pub(super) fn hit_end() -> Kind {
    Kind::Complete
}

/// The cell's outcome of a get that ended complete with other bytes than the named object's, or incomplete behind such a
/// byte: an error, since this cell has no outcome of its own for it.
pub(super) fn mismatched() -> Outcome {
    Outcome::Error
}

/// Does nothing: a tenure of this storage uses each journal block and each checkpoint slot once, so it has no second use
/// to end.
pub(super) fn stray(storage: &Storage<TestPlatform>) {
    let _ = storage;
}
