//! The tenure's calls of what the tree of the kind's start commit lacks, in this tree's form: each function makes the call that the module makes in this tree, and each type names this tree's type. `tenure_form.start.rs`, which no `mod` line names, holds the same functions with the same signatures and the same type names in the start commit's form, and a lay of the module over that commit puts it in this file's place. A case of `tenure_tests` holds the two files to one list of functions, signatures and type names.

use std::ffi::OsString;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::MutexGuard;

use super::super::cell::binding::{OwnerLock, Recorded};
use super::super::cell::inputs::Inputs;
use super::super::cell::measure::{Device, Reads, Steps, Tenures};
use super::super::cell::ops::Outcome;
use super::super::cell::owner::Shape;
use super::super::cell::phases::Plan;
use super::super::cell::record::Ended;
use super::super::cell::state;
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

/// The cell's values of a tenure in the state directory `state`, for the measure case's tenure over the bound volume. `admitted` holds the device and inode numbers of the directory the run was admitted in, or `None` where they could not be read: this tree's cell has a member for them, and the io2 stand's tenure holds its lock to the numbers it reads itself from the descriptor it is lent, with which these have to agree.
pub(super) fn tenures<'t>(
    (state, admitted): (&'t Path, Option<(u64, u64)>),
    binding: &'t Recorded,
    shape: &'t Shape,
    scope: (&'t str, u64),
    limit_us: u64,
    boot: &'t str,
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

/// The cell's probe of the run's volume under the owner lock, held to `admitted`, the serial that the run's caller admitted where it named one: the io2 module's own probe of this tree.
pub(super) fn probed(
    admitted: Option<&str>,
    inputs: &Inputs,
    kind: &dyn Reads,
    lock: &OwnerLock,
) -> Result<Device, String> {
    super::super::io2::cell_form::device(admitted, inputs, kind, lock)
}

/// The serial that the caller names in `KESTRIKE_CELL_ADMITTED_SERIAL`, by one read of the variable, or the refusal of a value of another form by that name: the io2 module's own read of this tree.
pub(super) fn serial_named(
    var: &dyn Fn(&str) -> Option<OsString>,
) -> Result<Option<String>, String> {
    super::super::io2::measure::serial_named(var)
}

/// The cell's seal of a run's end, through the publication, the retirement and the sync of its caller: this tree's `sealed_by`, which holds the entry `stood` that stood at the record's name ahead of the seal, hands `retire` the files of its publications with it, and calls `settle` behind a replaced publication and behind a retirement that removed nothing.
pub(super) fn sealed_over(
    ended: Ended,
    stood: Option<File>,
    publish: &mut dyn FnMut(&[u8]) -> (Option<File>, io::Result<()>),
    retire: &mut dyn FnMut(&[File]) -> bool,
    settle: &dyn Fn(&str),
) -> Ended {
    let retire = |held: &[File]| retire(held);
    super::super::cell::measure::sealed_by(ended, stood, |line| publish(line), retire, settle)
}

/// The entry that stands at `name` in the state directory `dir` ahead of a seal, as this tree's seal holds it.
pub(super) fn standing(dir: &Path, name: &str) -> Option<File> {
    state::named(dir, name)
}

/// One publication of a record's bytes at `name` in `dir`, as this tree's seal makes it: the file that it wrote, where the writer handed that file back, beside its result.
pub(super) fn published(dir: &Path, name: &str, bytes: &[u8]) -> (Option<File>, io::Result<()>) {
    state::published(dir, name, bytes)
}

/// The retirement of the files `held` of a seal from `name` in `dir`, as this tree's seal makes it: each file is handed to the cell's `state::unlinked` in turn, and the retirement returns whether it was handed a file and no removal removed an entry or failed.
pub(super) fn retired(dir: &Path, name: &str, held: &[File]) -> bool {
    let nothing = |file: &&File| match state::unlinked(dir, name, file) {
        Ok(removed) => !removed,
        Err(error) => state::replaced(&error),
    };
    !held.is_empty() && held.iter().filter(nothing).count() == held.len()
}

/// The cell's inputs as a judge run of the checker reads them: the state directory for the tool runner's stage file, the tools' path, the checkout the program is handed and the workload file, beside the run and the cycle. Every other member is the measure run's and is nothing here.
pub(super) fn judging_inputs(
    (run, cycle): (&str, u64),
    state: &Path,
    (tools, top, workload): (PathBuf, PathBuf, PathBuf),
    limit_s: u64,
) -> Inputs {
    Inputs {
        run: run.to_owned(),
        cycle,
        device: PathBuf::new(),
        bytes: 0,
        state: state.to_owned(),
        limit_s,
        wc_manifest: PathBuf::new(),
        workload,
        seed: 0,
        commit: String::new(),
        tools,
        top,
        class: String::new(),
        targets: None,
        shape: None,
        step: None,
        hugepages: None,
        admitted_serial: None,
        volume_rates: None,
        composed: false,
    }
}
