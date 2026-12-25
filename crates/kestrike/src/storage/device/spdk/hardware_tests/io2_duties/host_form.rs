//! The two host calls whose form differs between the trees the module is built in, in this tree's form.
//! `host_form.start.rs` holds the same functions in the start commit's form.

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
use crate::storage::{CpuSet, Storage};

/// Starts the store lane in `scope` over `client`. A failed start drops the client in either form: this tree's
/// [`Lane::start`] leaves it in its place, which ends here, and the start commit's takes it by value.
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
    Lane::start(gate, scope, &mut Some(client), storage, cpus)
}

/// The hand-over of a bring-up's final status, in one try. `sink` takes the line of a load held on a clock refusal,
/// which the start commit's [`Handover`] has no member for.
pub(super) fn handover<'w>(
    (holder, shard, run): (Holder, Shard, Run),
    (status, sink): (&'w StatusCell, &'w mut dyn Write),
    recovery: RecoveryStatus,
) -> Handover<'w> {
    Handover {
        holder,
        shard,
        run,
        status,
        recovery,
        tries: 1,
        sink,
    }
}
