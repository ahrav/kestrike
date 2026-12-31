//! The tenure's calls of what the tree of the kind's start commit lacks, in this tree's form: each function makes the call that the module makes in this tree, and each type names this tree's type. `tenure_form.start.rs`, which no `mod` line names, holds the same functions with the same signatures and the same type names in the start commit's form, and a lay of the module over that commit puts it in this file's place. A case of `tenure_tests` holds the two files to one list of functions, signatures and type names.

use std::path::Path;
use std::sync::MutexGuard;

use super::super::cell::ops::Outcome;
use super::super::cell::owner::Shape;
use super::super::cell::phases::Plan;
use crate::failover::records::{Layout, ShardRecord};
use crate::failover::retire::Target;
use crate::storage::checkpoint::{PossiblyNamed, SuffixBounds, SuffixLimits, WriteRefused};
use crate::storage::owner::Pool;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::recovery::Capture;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store::{Client, Read};
use crate::storage::warm_cycle::RigVolume;
use crate::storage::{
    Disk, FillPublishError, FillReserveError, GateError, ServingAuthority, Storage,
};

/// What a rig answers for its device directory: the directory's path beside the handle that holds it.
pub(super) type AdmittedDevice<'d> = super::super::cell::owner::AdmittedDevice<'d>;

/// What the open keeps of the device directory for the retirement of its authorization: the handle that holds the admitted directory, where the directory stands.
pub(super) type HeldDevice = Option<super::super::cell::binding::DeviceDir>;

/// The path of the device directory that `admitted` names, and what the open keeps of it.
pub(super) fn device_parts(admitted: AdmittedDevice<'_>) -> (&Path, HeldDevice) {
    admitted
}

/// Retires the device's authorization of `serial` in the directory that `held` holds.
pub(super) fn revoked(held: &HeldDevice, serial: &str) -> std::io::Result<()> {
    super::super::cell::owner::revoke(held.as_ref(), serial)
}

/// The authority a cold open attaches under: `authority` with the plan's `layout`, which the attach binds.
pub(super) fn cold_authority(authority: ServingAuthority, layout: Layout) -> ServingAuthority {
    super::super::cell::binding::cold_authority(authority, layout)
}

/// The outcome of a get whose bytes, length, split, key or version are not the requested object's.
pub(super) fn mismatched() -> Outcome {
    Outcome::Mismatched
}

/// Whether a publication's `error` is one of the causes that read `Refused`: the index, a contended gate, the budget or the suffix log.
pub(super) fn publish_refused(error: &FillPublishError) -> bool {
    matches!(
        error,
        FillPublishError::IndexFull
            | FillPublishError::Contended
            | FillPublishError::BudgetExhausted
            | FillPublishError::History(_)
    )
}

/// Whether a reservation's `error` is a cause of the suffix log, which no storage-level fill is asked for.
pub(super) fn reserve_unasked(error: &FillReserveError) -> bool {
    matches!(
        error,
        FillReserveError::HistoryUnready | FillReserveError::HistoryFull
    )
}

/// The limits of the tenure's log over `journal` blocks, which is its uncertified bound, with a rest of fifty milliseconds.
pub(super) fn limits(
    flush_ns: u64,
    queue_blocks: usize,
    oldest_ns: u64,
    journal: u64,
) -> SuffixLimits {
    SuffixLimits {
        flush_ns: flush_ns as u32,
        queue_blocks,
        oldest_ns,
        uncertified: journal,
        rest_ns: 50_000_000,
    }
}

/// One try at the capture mutex of `pool` by the try a membership change makes, which settles a poisoned mutex.
pub(super) fn membership(pool: &Pool) -> Result<MutexGuard<'_, Capture>, GateError> {
    pool.capture_membership_guard()
}

/// Asks for the opening of the suffix log of `storage` over the record `held`, under `bounds`, and returns the record the store committed beside whether the log reads open.
pub(super) fn suffix_opened(
    client: &mut Client<Shared, MemLog>,
    possible: &mut PossiblyNamed,
    held: (Read<ShardRecord>, Target),
    storage: &Storage<TestPlatform>,
    bounds: SuffixBounds,
) -> Result<(Read<ShardRecord>, bool), WriteRefused> {
    let log = (storage, &[][..]);
    crate::storage::checkpoint::tests::open_suffix_under_refused_bounds(
        client, possible, held, log, bounds,
    )
    .0
}

/// Has `volume` count every durable block of the log as certified: the tenure's store takes no step behind the opening.
pub(super) fn certified<D: Disk>(volume: &mut RigVolume<'_, '_, D>) {
    volume.certify_to(u64::MAX);
}

/// A plan of the cell's phases, for a run of the module's cases: `population` objects at `rate` gets a second, the seconds of the steady phase, of the saturation, of the restart's span and at most of the refill, and the bounds of the clock and of the samples text. This tree's plan can state a count of fills in flight and a full volume, and states neither here.
pub(super) fn plan(
    shape: Shape,
    run: &str,
    (population, rate): (u64, u64),
    [steady_s, saturation_s, restart_span_s, refill_cap_s]: [u64; 4],
    (limit_us, samples_limit): (u64, u64),
) -> Plan {
    Plan {
        shape,
        run: run.to_owned(),
        population,
        rate,
        steady_s,
        saturation_s,
        restart_span_s,
        refill_cap_s,
        limit_us,
        samples_limit,
        fills: None,
        full: false,
    }
}
