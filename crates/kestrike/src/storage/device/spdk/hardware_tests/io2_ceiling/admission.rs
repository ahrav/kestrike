//! The admission of a characterization of the raw volume: the refusals of a run that are made ahead of its mark and its first tool, in one order, and behind them what the run holds.
//!
//! - NOTHING-WRITTEN: the admission starts no tool and writes no byte of the volume.
//! - ONE-HOLDER: an admitted run holds the guard and the owner lock of one directory, and the volume's read and the node's check stand behind both. The state path is compared with that directory once, directly behind the lock's acquisition, and a path moved later is not found here.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use super::super::cell::binding::{self, Host, OwnerLock};
use super::super::cell::inputs::Inputs;
use super::super::cell::json;
use super::super::cell::measure::{Checked, Reads, checked, clock_us, regular, settled};
use super::super::cell::tools::{Pinned, Tools, children_awaited, limits_as_errors};
use super::super::io2::admission::admitted;
use super::super::io2::measure::{AdmittedDir, reread, stepped};
use super::alone::held_alone;
use super::cell_form::serial_named;
use super::fio::{fio_named, fio_of, fio_placed};
use super::held::{guarded_lock_beside, held_admitted};
use super::node::{Held, UNNAMED, node_held, node_kept};
use super::probe::probed;
use super::reserved::{aliased, colliding_input, reserved_input, serial_reader, unlocked};
use super::sums::Sums;

/// The class `characterization` alone. Every other class is a measure of the cache, and a raw figure recorded under one would stand as the cache's.
fn class_admitted(class: &str) -> Result<(), String> {
    match class {
        "characterization" => Ok(()),
        _ => Err(
            "KESTRIKE_CELL_CLASS: this entry characterizes the raw volume, under the class characterization alone"
                .to_owned(),
        ),
    }
}

/// The refusal of a workload whose `rates.miss_share` is 0, by the workload's variable. `fio-run` refuses such a workload as well, with an exit that a run reads as a writer whose end is not proven, so the refusal stands here, ahead of the state directory's creation.
fn misses_admitted(bytes: &[u8]) -> Result<(), String> {
    use json::Value as Read;
    let top = match json::parse(bytes) {
        Ok(Read::Object(top)) => top,
        _ => Vec::new(),
    };
    let rates: &[(String, Read)] = match member(&top, "rates") {
        Some(Read::Object(rates)) => rates,
        _ => &[],
    };
    let none = match member(rates, "miss_share") {
        Some(Read::Integer(share)) => *share == 0,
        Some(Read::Decimal(share)) => (share.strip_prefix("0."))
            .is_some_and(|digits| digits.bytes().all(|digit| digit == b'0')),
        _ => false,
    };
    match none {
        true => Err(
            "KESTRIKE_CELL_WORKLOAD: its rates.miss_share is 0, so the raw run has no write to measure, and fio-run refuses it before it starts fio"
                .to_owned(),
        ),
        false => Ok(()),
    }
}

/// What `RECORD` states of the requests that fio keeps in flight for the two raw rates under the workload `bytes`: `measure-judge` gives both jobs `rates.concurrency`, and 1 to the writes where `rates.raw_flush` is true, which then stands as what cut them. Null for bytes that lack one of the two, which the cell's input check refuses.
pub(super) fn raw_depth(bytes: &[u8]) -> serde_json::Value {
    use json::Value as Read;
    let stated = || {
        let Read::Object(top) = json::parse(bytes).ok()? else {
            return None;
        };
        let Read::Object(rates) = member(&top, "rates")? else {
            return None;
        };
        let (Read::Integer(depth), Read::Bool(flushed)) =
            (member(rates, "concurrency")?, member(rates, "raw_flush")?)
        else {
            return None;
        };
        let writes = if *flushed { 1 } else { *depth };
        let cut_by = flushed.then_some("rates.raw_flush");
        Some(serde_json::json!({"reads": depth, "writes": writes, "writes_cut_by": cut_by}))
    };
    stated().unwrap_or_default()
}

/// The seconds of the raw run's five timed sections, three of `steady_s` and two of `saturation_s`, in a width that no two durations of 64 bits pass.
fn timed_s((steady_s, saturation_s): (u64, u64)) -> u128 {
    u128::from(steady_s) * 3 + u128::from(saturation_s) * 2
}

/// The refusal of a limit at or below the timed sections, by the limit's variable: a limit that ends `fio-run` can leave the fio it started writing. The job that fills the span has no stated length, so a limit above this floor can still end a run.
fn limit_admitted(limit_s: u64, spans: (u64, u64)) -> Result<(), String> {
    let timed_s = timed_s(spans);
    match u128::from(limit_s) > timed_s {
        true => Ok(()),
        false => Err(format!(
            "KESTRIKE_CELL_LIMIT_S: not above the {timed_s} seconds of the raw run's timed jobs"
        )),
    }
}

/// The member `key` of a JSON object's `members`, as the cell's reader kept them.
pub(super) fn member<'m>(
    members: &'m [(String, json::Value)],
    key: &str,
) -> Option<&'m json::Value> {
    (members.iter().find(|(name, _)| name == key)).map(|(_, value)| value)
}

/// What an admitted run holds. The guard and the owner lock are held for as long as this value lives.
pub(super) struct Admission {
    pub(super) inputs: Inputs,
    pub(super) kind: String,
    /// The workload's open-loop rate.
    pub(super) rate: u64,
    pub(super) limit_us: u64,
    /// The microseconds of the raw run's timed sections.
    pub(super) timed_us: u64,
    pub(super) sums: Sums,
    /// What [`raw_depth`] states of the workload.
    pub(super) raw_depth: serde_json::Value,
    /// The sealed copy of the workload file's bytes as read behind the input check. They equal the read ahead of that check and parse to the workload it admitted.
    pub(super) workload: Pinned,
    pub(super) executable_sha256: String,
    /// `Err` names the step at which the sealed image was refused. The admission passes it on and refuses nothing for it.
    pub(super) tools: Result<Tools, String>,
    pub(super) fio: PathBuf,
    pub(super) fio_sha256: String,
    pub(super) namespace: String,
    pub(super) host: Host,
    pub(super) boot: String,
    /// The bytes of the whole volume, as the probe read them.
    pub(super) length: u64,
    /// The volume's kernel node, held open until this value is dropped, with the serial and the device number that the run states.
    pub(super) node: Held,
    _guard: AdmittedDir,
    lock: OwnerLock,
}

impl Admission {
    /// The owner lock, by reference alone, so that no caller takes it out and ends it ahead of the run.
    pub(super) fn lock(&self) -> &OwnerLock {
        &self.lock
    }
}

/// The admission of a characterization over the variables `var`. It sets the process's dispositions of `SIGXFSZ` and `SIGCHLD` first. The first checks of the variables' form and the checks of the workload's content stand ahead of the state directory's creation. Behind it fio's path is checked again and its program is read, the inputs and that program are compared with the entries of the guarded directory and of the cell's device directory, and the volume is read under the guard and the owner lock. A refusal behind the creation leaves the directory.
///
/// # Errors
///
/// The text of the first refusal. It opens with the refused variable's name, but where the caller is not shown to be root in the host's PID namespace, for which a namespace that cannot be read counts as well, and but for a workload of another kind, a shape that the input check's dry attach refuses, which opens with `shape-record`, and what the host refuses: a signal's disposition, the clock, the CPUs, the hugepages, the test executable and the device directory.
pub(super) fn admission(var: &dyn Fn(&str) -> Option<OsString>) -> Result<Admission, String> {
    limits_as_errors().and_then(|()| children_awaited())?;
    if let Some(refusal) = stepped(var) {
        return Err(refusal.to_owned());
    }
    let serial = serial_named(var)?;
    let var = &serial_reader(var, serial.as_deref());
    // The input check seals a copy of the tools, which a run starts as root, so their path is held ahead of it: behind this read no other account can change what the seal takes.
    if let Some(tools) = var("KESTRIKE_CELL_TOOLS") {
        held_alone("TOOLS", Path::new(&tools))?;
    }
    let first = var("KESTRIKE_CELL_WORKLOAD").and_then(|path| regular(Path::new(&path)).ok());
    let Checked {
        inputs,
        workload,
        plan,
        executable_sha256,
        tools,
        ..
    } = checked(var)?;
    class_admitted(&inputs.class)?;
    if let Some(name) = reserved_input(var, &inputs) {
        return Err(name.to_owned());
    }
    fio_named(var)?;
    let named = serial.as_deref().ok_or(UNNAMED)?;
    let spans = (plan.steady_s, plan.saturation_s);
    limit_admitted(inputs.limit_s, spans)?;
    let sums = Sums::of_workload(&workload).ok_or(
        "KESTRIKE_CELL_WORKLOAD: its classes give no conversion of a raw rate to body bytes a second: no class has a weight, or the classes of one whole-block length hold no whole percent of the weights",
    )?;
    let bytes = reread(&inputs, &workload, first.as_deref())?;
    misses_admitted(&bytes)?;
    // This copy is the one that a run hands both tools, so what `fio-run` writes follows from these bytes and from no later read of the file's name.
    let sealed = Pinned::of(&bytes).map_err(|error| {
        format!(
            "KESTRIKE_CELL_WORKLOAD: its sealed copy: {:?}",
            error.kind()
        )
    })?;
    let host = Host::system();
    // SAFETY: `geteuid` has no precondition.
    if unsafe { libc::geteuid() } != 0 || !host.in_initial_pid_namespace().is_ok_and(|own| own) {
        return Err("characterize runs as root in the host's PID namespace".to_owned());
    }
    let binder = admitted(var, host, &inputs.state, &workload.kind)?;
    settled(&inputs.state, 0)?;
    held_alone("STATE", &inputs.state)?;
    let mut now = clock_us;
    let (fio, fio_sha256) = fio_of(var, &inputs.state, (&mut now, plan.limit_us))?;
    // The lock's acquisition can change the mode of its file, remove staged records and move the discarded one, so the inputs are compared with those entries ahead of it.
    let beside = Path::new(super::super::cell::device::DEVICE_DIR);
    let free = |held: &Path| unlocked(var, &inputs, held, &fio);
    let (guard, lock) = guarded_lock_beside(&inputs.state, 0, beside, free, OwnerLock::acquire)?;
    held_admitted(&binding::held_state(&lock), 0)?;
    // The checks ahead of the lock read the state path as it led then, so they are made again of the directory the lock holds.
    let held_inputs = Inputs {
        state: binding::held_state(&lock).join("."),
        ..inputs.clone()
    };
    let held_name =
        reserved_input(var, &held_inputs).or_else(|| colliding_input(var, &held_inputs));
    if let Some(name) = held_name {
        return Err(name.to_owned());
    }
    fio_placed(&held_inputs.state, &fio)?;
    // The checks above compare paths. A hard link of a reserved entry is found by its numbers alone.
    aliased(var, &inputs, &binding::held_state(&lock), &fio)?;
    // The probed volume is held to the serial that the caller names, ahead of all that a run does to it.
    let device = probed(&inputs.base(), OsStr::new(named), &binder, &lock)?;
    let host = binder.host().clone();
    // The node is held open from here to the run's end, so its number passes to no other volume in the run.
    let node = node_held(&host, (&device.serial, &device.namespace), &node_kept)?;
    Ok(Admission {
        kind: workload.kind.clone(),
        rate: plan.rate,
        limit_us: plan.limit_us,
        timed_us: u64::try_from(timed_s(spans).saturating_mul(1_000_000)).unwrap_or(u64::MAX),
        sums,
        raw_depth: raw_depth(&bytes),
        workload: sealed,
        executable_sha256,
        tools,
        fio,
        fio_sha256,
        namespace: device.namespace,
        host,
        boot: device.boot,
        length: device.size,
        node,
        _guard: guard,
        lock,
        inputs,
    })
}
