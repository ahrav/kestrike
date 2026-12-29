//! The nine calls whose form differs between the two trees that the module is built in, in this tree's form.
//! `host_form.start.rs` holds the same functions in the start commit's form.

use std::io::Write;
use std::path::Path;
use std::thread::Scope;

use super::super::cell::binding::Recorded;
use super::super::cell::measure::{Steps, Tenures};
use super::super::cell::ops::Outcome;
use super::super::cell::owner::Shape;
use crate::failover::poll::Holder;
use crate::failover::report::RecoveryStatus;
use crate::host::link::{Run, StatusCell};
use crate::host::serve::{Attachment, Handover};
use crate::host::time_namespace::Source;
use crate::host::{Duties, HostGate, Lane};
use crate::net::ownership::Shard;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::store::{Client, Store, WatermarkLog};
use crate::storage::{
    CpuSet, HostGrant, PhysicalClock, Storage, TickConfig, VolumeConfig, VolumeWatermarks,
};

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

/// The storage's test volume with `cpus` for its recovery helpers. It reads no affinity of the calling thread, where
/// `test_volume_with` does.
pub(super) fn volume_on(cpus: CpuSet, payload: usize, units: u64, slots: usize) -> VolumeConfig {
    crate::storage::test_volume_on(cpus, payload, units, slots)
}

/// The hand-over of a bring-up's final status, in one try. The start commit's [`Handover`] lacks two of the members set
/// here, `ended` and `sink`. The first labels the exit of the incarnation before this one, for the statuses that a
/// bring-up publishes on its way. A tenure runs one incarnation and none before it, so there is no exit to label.
/// `sink` takes the line of a load held on a clock refusal. The bring-up writes it on the owner's thread, so a call of
/// `sink` and the drop of what it answers never block, as [`Handover::sink`] asks.
pub(super) fn handover<'w>(
    (holder, shard, run): (Holder, Shard, Run),
    (status, sink): (&'w StatusCell, &'w mut dyn Write),
    recovery: RecoveryStatus,
) -> Handover<'w> {
    Handover {
        holder,
        shard,
        run,
        ended: None,
        status,
        recovery,
        tries: 1,
        sink,
    }
}

/// The shape of the first argument of [`recover`](crate::host::recover()) and of [`bring_up`](crate::host::bring_up())
/// for the gate type `G` that its user names: a borrow of the gate beside one of a time namespace's source.
pub(super) type Gated<'g, G> = (&'g G, &'g Source<'g>);

/// The gate beside the constant reading of the initial time namespace, as the host's cases hand it, so the tenure holds
/// its process to no time namespace on either tree: a caller that runs on a host and needs the product's check makes it
/// itself, as the gated owner's command does with [`Source::host`].
pub(super) fn gated(gate: &HostGate) -> Gated<'_, HostGate> {
    (gate, &Source::INITIAL)
}

/// The volume's watermarks, with one free slot kept. The start commit's [`VolumeWatermarks`] lacks the last three
/// members. Their values here charge no unit that a read holds apart from the retired allowance, and hold none of an
/// object's rights back.
pub(super) fn watermarks(low_units: u64, retired_units: u64) -> VolumeWatermarks {
    VolumeWatermarks {
        low_units,
        min_free_slots: 1,
        retired_units,
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
    }
}

/// Owes the duties a publication, which makes their next start due. This tree's duties start no pass at the policy's
/// time ceiling while the tenure's named checkpoint holds every change, and the start commit's start one at each
/// ceiling.
pub(super) fn owe<S: Store, L: WatermarkLog>(duties: &mut Duties<'_, S, L, TestPlatform>) {
    duties.owe_publication();
}

/// The storage side of the attach. The start commit's [`Attachment`] lacks the member `grant`. Here it is
/// [`HostGrant::UNSTATED`], the grant of a start that states no rate and grants no bytes, since the tenure's plan sizes
/// its storage and its command table by its shape's own values and by no grant of a host. The tenure's gate is
/// [`HostGate::qualified`], which reads no grant and holds the attach to no shape.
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
        grant: HostGrant::UNSTATED,
        tick,
    }
}

/// The cell's values of a tenure of `shape` over the volume of `binding`, in the state directory at `state`. This tree's
/// [`Tenures`] holds the device and inode numbers of the directory that the run was admitted in, which the start commit's
/// lacks. The io2 stand reads them from the directory itself and refuses a tenure whose values state others, zeros among
/// them where the run could not read its own.
pub(super) fn tenures<'t>(
    (state, admitted): (&'t Path, Option<(u64, u64)>),
    (binding, shape): (&'t Recorded, &'t Shape),
    scope: (&'t str, u64),
    (limit_us, boot): (u64, &'t str),
    binder: &'t dyn Steps,
) -> Tenures<'t> {
    Tenures {
        state,
        admitted: admitted.unwrap_or_default(),
        binding,
        shape,
        scope,
        limit_us,
        boot,
        binder,
    }
}

/// The cell's outcome of a get that ended complete with other bytes than the named object's, or incomplete behind such a
/// byte. The start commit's cell has no outcome of its own for it. Over either tree the io2 module's count takes it for a
/// failed get.
pub(super) fn mismatched() -> Outcome {
    Outcome::Mismatched
}

mod mismatched_tests {
    use super::super::super::cell::ops::Outcome;

    /// This tree's cell names the outcome, and the judge of the samples refuses a file that holds one. The module's other
    /// cases take the outcome from the form, so this one alone fails where the form answers another failure.
    #[test]
    fn a_get_of_other_bytes_ends_mismatched_over_this_tree_s_cell() {
        assert_eq!(super::mismatched(), Outcome::Mismatched);
    }
}
