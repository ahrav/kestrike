//! The sixteen calls whose form differs between the two trees that the module is built in, in the start commit's form.
//! The lay copies this file over `host_form.rs`, which holds the same functions in the measured tree's form.

use std::io::Write;
use std::ops::Range;
use std::path::Path;
use std::thread::Scope;

use serde_json::Value;

use super::super::cell::binding::Recorded;
use super::super::cell::measure::{Steps, Tenures};
use super::super::cell::ops::Outcome;
use super::super::cell::owner::Shape;
use crate::failover::poll::Holder;
use crate::failover::report::RecoveryStatus;
use crate::host::link::{Run, StatusCell};
use crate::host::serve::{Attachment, Endpoint, Handover};
use crate::host::{Duties, HostGate, Lane};
use crate::net::ownership::Shard;
use crate::net::{
    Datagrams, FRAGMENT_LEN, Keys, Kind, Owner, OwnerConfig, PacketPool, PutConfig, RequestId,
};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::store::{Client, Store, WatermarkLog};
use crate::storage::{
    CpuSet, Disk, HostShare, IO_UNIT, NodeMask, PhysicalClock, Platform, RecordConfig,
    RecoveryLimits, Storage, TEST_CLOCK, TEST_FEED, TickConfig, VolumeConfig, VolumeWatermarks,
    work_bound,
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

/// The cell's values of a tenure of `shape` over the volume of `binding`, in the state directory at `state`. This cell's
/// [`Tenures`] holds no numbers of the admitted directory. The io2 stand reads them from the directory itself and holds
/// the tenure's lock to them.
pub(super) fn tenures<'t>(
    (state, admitted): (&'t Path, Option<(u64, u64)>),
    (binding, shape): (&'t Recorded, &'t Shape),
    scope: (&'t str, u64),
    (limit_us, boot): (u64, &'t str),
    binder: &'t dyn Steps,
) -> Tenures<'t> {
    let _ = admitted;
    Tenures {
        state,
        binding,
        shape,
        scope,
        limit_us,
        boot,
        binder,
    }
}

/// The data packets of the owner's receive pool, beside its reserve: a window for each PUT, which this owner copies out of
/// the packets.
pub(super) fn data_packets(put: &PutConfig) -> u32 {
    put.puts * put.window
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

/// The bytes of fragment `index` of a fill of `len` bytes, none behind the last one: each fragment but the last is
/// [`FRAGMENT_LEN`] long on this wire, so the client is not asked.
pub(super) fn fragment<'m, T: Datagrams<'m>>(
    client: &crate::net::Client<'m, T>,
    fill: RequestId,
    index: u32,
    len: usize,
) -> Option<Range<usize>> {
    let _ = (client, fill);
    let start = index as usize * FRAGMENT_LEN as usize;
    (start < len).then(|| start..len.min(start + FRAGMENT_LEN as usize))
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

/// Changes nothing and names no limit: this owner's put configuration holds no small puts, and its log no cap on the
/// pacing deadline that a caller sets.
pub(super) fn classes(put: &mut PutConfig, small: u32) -> [Option<u64>; 3] {
    let _ = (put, small);
    [None; 3]
}

/// The figures of the owner's report that `RECORD` states, by name, as the other form names them.
pub(super) const REPORTED: &[&str] = &[
    "failed_publish",
    "failed_receive",
    "lends",
    "record_waiters",
    "record_waits",
    "refused_class",
    "reserve_refused_bootstrapping",
    "room_waiters",
    "room_waits",
];

/// The figures of [`REPORTED`], each null: this tree is the baseline's, whose record states none of them, also the three
/// that this owner's report holds.
pub(super) fn reported<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
    owner: &Owner<'_, 'a, '_, P, D, T>,
) -> Value {
    let _ = owner;
    REPORTED.iter().map(|&name| (name, Value::Null)).collect()
}
