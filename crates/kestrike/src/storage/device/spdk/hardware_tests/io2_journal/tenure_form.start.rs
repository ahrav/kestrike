//! The tenure's calls of what the tree of the kind's start commit lacks, in that commit's form: each function does what the start commit's storage and cell offer in the place of the call that `tenure_form.rs` makes. No `mod` line names this file: a lay of the module over the start commit puts it in the place of `tenure_form.rs`, which holds the same functions with the same signatures and the same type names in this tree's form. A case of `tenure_tests` holds the two files to one list of functions, signatures and type names.

use std::ffi::OsString;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::MutexGuard;

use super::super::cell::binding::{OwnerLock, Recorded};
use super::super::cell::inputs::{Inputs, Reader};
use super::super::cell::measure::{self, Device, Reads, Steps, Tenures};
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

/// What a rig of the start commit's cell answers for its device directory: its path alone.
pub(super) type AdmittedDevice<'d> = &'d Path;

/// What the open keeps of the device directory for the retirement of its authorization: the start commit's cell retires by the path.
pub(super) type HeldDevice = std::path::PathBuf;

/// The path of the device directory that `admitted` names, and what the open keeps of it.
pub(super) fn device_parts(admitted: AdmittedDevice<'_>) -> (&Path, HeldDevice) {
    (admitted, admitted.to_owned())
}

/// Retires the device's authorization of `serial` in the directory that `held` names.
pub(super) fn revoked(held: &HeldDevice, serial: &str) -> std::io::Result<()> {
    super::super::cell::owner::revoke(held, serial)
}

/// The authority a cold open attaches under. The start commit's attach binds no layout, so this form hands the authority on as it stands.
pub(super) fn cold_authority(authority: ServingAuthority, layout: Layout) -> ServingAuthority {
    let _ = layout;
    authority
}

/// The outcome of a get whose bytes, length, split, key or version are not the requested object's. The start commit's cell holds no outcome of its own for it and ends such a get with the error, as this form does.
pub(super) fn mismatched() -> Outcome {
    Outcome::Error
}

/// Whether a publication's `error` is one of the causes that read `Refused`: the index, a contended gate, the budget or the suffix log. The start commit's history cause carries no value.
pub(super) fn publish_refused(error: &FillPublishError) -> bool {
    matches!(
        error,
        FillPublishError::IndexFull
            | FillPublishError::Contended
            | FillPublishError::BudgetExhausted
            | FillPublishError::History
    )
}

/// Whether a reservation's `error` is a cause of the suffix log. The start commit's reservation has none.
pub(super) fn reserve_unasked(error: &FillReserveError) -> bool {
    let _ = error;
    false
}

/// The limits of the tenure's log over `journal` blocks, which is its uncertified bound. The start commit's limits hold no rest time.
pub(super) fn limits(
    flush_ns: u64,
    queue_blocks: usize,
    oldest_ns: u64,
    journal: u64,
) -> SuffixLimits {
    SuffixLimits {
        flush_ns,
        queue_blocks,
        oldest_ns,
        uncertified: journal,
    }
}

/// One try at the capture mutex of `pool` by the try a membership change makes, which settles a poisoned mutex.
pub(super) fn membership(pool: &Pool) -> Result<MutexGuard<'_, Capture>, GateError> {
    pool.capture_membership_lock()
}

/// Asks for the opening of the suffix log of `storage` over the record `held`, under `bounds`, by the start commit's own opening, and returns the record the store committed beside whether the log reads open.
pub(super) fn suffix_opened(
    client: &mut Client<Shared, MemLog>,
    possible: &mut PossiblyNamed,
    held: (Read<ShardRecord>, Target),
    storage: &Storage<TestPlatform>,
    bounds: SuffixBounds,
) -> Result<(Read<ShardRecord>, bool), WriteRefused> {
    crate::storage::checkpoint::open_suffix(client, possible, held, (storage, &[]), bounds)
}

/// The start commit's volume holds no certified end of its own, so this form does nothing.
pub(super) fn certified<D: Disk>(volume: &mut RigVolume<'_, '_, D>) {
    let _ = volume;
}

/// A plan of the cell's phases, for a run of the module's cases: `population` objects at `rate` gets a second, the seconds of the steady phase, of the saturation, of the restart's span and at most of the refill, and the bounds of the clock and of the samples text. The start commit's plan has no member for a count of fills in flight or for a full volume.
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
    }
}

/// The cell's values of a tenure in the state directory `state`, for the measure case's tenure over the bound volume. The start commit's cell has no member for the numbers of the admitted directory: the io2 stand's tenure holds its lock to the numbers it reads itself from the descriptor it is lent, and over this cell that hold is the only one.
pub(super) fn tenures<'t>(
    (state, admitted): (&'t Path, Option<(u64, u64)>),
    binding: &'t Recorded,
    shape: &'t Shape,
    scope: (&'t str, u64),
    limit_us: u64,
    boot: &'t str,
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

/// The cell's probe of the run's volume under the owner lock, held to `admitted`, the serial that the run's caller admitted where it named one. The start commit's cell takes no serial, and the io2 module that stands beside this form has no probe that does, so this form compares the serial that the probe answers, which writes nothing.
pub(super) fn probed(
    admitted: Option<&str>,
    inputs: &Inputs,
    kind: &dyn Reads,
    lock: &OwnerLock,
) -> Result<Device, String> {
    let device = measure::device(&inputs.base(), kind, lock)?;
    match admitted.is_none_or(|serial| serial == device.serial) {
        true => Ok(device),
        false => Err(format!(
            "the volume's serial reads {:?}, and KESTRIKE_CELL_ADMITTED_SERIAL names another",
            device.serial
        )),
    }
}

/// The serial that the caller names in `KESTRIKE_CELL_ADMITTED_SERIAL`, by one read of the variable, or the refusal of a value of another form by that name. The io2 module that stands beside this form has no such read and this cell no writer of a shown value, so the kind's rule is stated here, with the value whole.
pub(super) fn serial_named(
    var: &dyn Fn(&str) -> Option<OsString>,
) -> Result<Option<String>, String> {
    let Some(value) = var("KESTRIKE_CELL_ADMITTED_SERIAL") else {
        return Ok(None);
    };
    let refused = |value: &str, rule: &str| {
        Err(format!(
            "{}: {value}: {rule}",
            Reader::name("ADMITTED_SERIAL")
        ))
    };
    match value.into_string() {
        Ok(serial) if crate::bind::is_serial(&serial) => Ok(Some(serial)),
        Ok(serial) => {
            let rule = "1 to 20 printable ASCII characters with no space and no =";
            refused(&serial, rule)
        }
        Err(value) => refused(&value.to_string_lossy(), "a value in UTF-8"),
    }
}

/// The cell's seal of a run's end, through the publication and the retirement of its caller: the start commit's `sealed_by`, which takes a publication's result alone and a retirement of no argument. It holds no entry that stood at the record's name ahead of the seal and no file of a publication, and makes no sync behind a retirement, so `stood` and `settle` go unused here, each publication's file is dropped, and `retire` is handed no file.
pub(super) fn sealed_over(
    ended: Ended,
    stood: Option<File>,
    publish: &mut dyn FnMut(&[u8]) -> (Option<File>, io::Result<()>),
    retire: &mut dyn FnMut(&[File]) -> bool,
    settle: &dyn Fn(&str),
) -> Ended {
    let _ = (stood, settle);
    let retire = || {
        retire(&[]);
    };
    measure::sealed_by(ended, |line| publish(line).1, retire)
}

/// The entry that stands at `name` in the state directory `dir` ahead of a seal. The start commit's seal holds none.
pub(super) fn standing(dir: &Path, name: &str) -> Option<File> {
    let _ = (dir, name);
    None
}

/// One publication of a record's bytes at `name` in `dir`, as the start commit's seal makes it: its writer hands no file back.
pub(super) fn published(dir: &Path, name: &str, bytes: &[u8]) -> (Option<File>, io::Result<()>) {
    (None, state::publish(dir, name, bytes))
}

/// The retirement of a seal from `name` in `dir`, as the start commit's seal makes it: the entry at the name is removed, whatever file it is, and the removal's result is dropped. It returns false: that seal makes no sync behind a retirement.
pub(super) fn retired(dir: &Path, name: &str, held: &[File]) -> bool {
    let _ = held;
    let _ = state::remove(dir, name);
    false
}

/// The cell's inputs as a judge run of the checker reads them: the state directory for the tool runner's stage file, the tools' path, the checkout the program is handed and the workload file, beside the run and the cycle. Every other member is the measure run's and is nothing here. The start commit's inputs hold no admitted serial, no stated rates of the volume and no composed workload.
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
    }
}
