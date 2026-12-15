//! The ignored case `measure` of the kind `io2`: the cell's measured run, with the capture tenure ahead of the five phases in the one tenure of the device's environment, a judge run over each arm's samples file and the capture arm's member in `RECORD`.
//!
//! The arm "none" runs through `phases::gated` over the cell's own bench, and its judge's lines are relayed as they are. The capture arm's lines are relayed only where [`Captured::stands`] holds; where it does not, or the capture samples' judge refuses, the run prints the arm "none" alone and `RECORD` states what kept the capture arm's lines back. The case takes no step gate.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::super::cell::binding::{self, HeldLog, Host, Manifest, OwnerLock};
use super::super::cell::inputs::{Inputs, USAGE, Workload};
use super::super::cell::measure::{
    Admitted, Checked, Concluded, Device, MARK_PAUSE, Standing, Steps, Tenures, Untenured, admit,
    approved, begun, bind, checked, clock_us, concluded, device, finished_held, generator, guarded,
    handed_back, handed_serial, held_to, inside, load_of, mark_written, parted, published, queued,
    regular, release, runnable, sealing_inputs, settled, shed, staged, timely,
};
use super::super::cell::phases::{Ran, gated};
use super::super::cell::record::{
    Binding, Ended, LOAD_SOURCE, Provenance, Released, SAMPLES, ended,
};
use super::super::cell::said;
use super::super::cell::samples::Samples;
use super::super::cell::state;
use super::super::cell::tools::{
    Clock, Pinned, Printed, Tools, children_awaited, judged, limits_as_errors, sha256_of, taped,
};
use super::admission::{Io2, admitted};
use super::relay::{CAPTURED, SUFFIX, amended, copies, record, renamed};
use super::stand::{Volume, tenured};
use super::tenure::{Captured, captured};
use crate::storage::warm_cycle;

/// The name of the capture tenure's samples file in the state directory.
pub(super) const CAPTURE_SAMPLES: &str = "cell-samples-capture";

const NOTE: &str = "\
The shared usage text names the case of kind ebs. This entry measures a workload of kind io2 on one Multi-Attach
io2 volume, which it binds as that text's volume: run its own ignored case in place of the case that text names:
  <test executable> --ignored --exact storage::device::spdk::hardware_tests::io2::measure::measure --nocapture
with that text's variables, less KESTRIKE_CELL_STEP, which this entry refuses.
A run has two arms on one tape and one seed. The arm capture runs first, in a tenure of its own: a zeroing, a
cold open, a load of the same population, then the steady rows whose key lies below the population and the
saturation rows, with one capture pass in flight that writes its checkpoint units at one pace and publishes
nothing. The arm none is that text's five phases. The capture tenure's samples file is cell-samples-capture in
the state directory: an input at or below that name there is refused as one at a name of that text's run is,
and an admitted run removes that file of an earlier run ahead of the bind and is refused where an entry that is
no regular file stands at the name. The judge runs
on each samples file. Of the capture file's lines the run relays hit-latency-p50, hit-latency-p99 and
hit-throughput, each with -capture behind its target's name; with a targets file each judge run reads a copy
of it: the rows with no -capture suffix, and the -capture rows with the suffix taken off.
The capture lines are printed only where the pass stood in flight for 95 percent or more of each capture span
and released for none of either, ran to its end with its cut proven intact, and the capture samples' judge
exited 0; RECORD's capture states the capture samples' digest, the tenure's open, each span's length with the
microseconds in flight and released, the pass's units and pace, and what kept the lines back.";

fn usage(why: &str) -> i32 {
    said::said(format_args!("measure: {why}\n{USAGE}\n{NOTE}"));
    2
}

fn load() -> Option<String> {
    let source = Path::new(LOAD_SOURCE);
    load_of(source.parent()?, source)
}

/// What a tenure's two arms left: the capture tenure and the five phases.
pub(super) struct Arms {
    pub(super) capture: Captured,
    pub(super) none: Ran,
}

impl Arms {
    /// The last session an open of either arm took, which the store is advanced past behind the tenure.
    pub(super) fn last_session(&self) -> Option<u64> {
        let opens = (self.capture.open.iter()).chain(&self.none.opens);
        opens.filter_map(|open| open.session).max()
    }
}

/// The inputs of the two judge runs: with a targets file each holds the path of its arm's sealed copy, and the copies live as long as this value.
pub(crate) struct Judging {
    pub(crate) none: Inputs,
    pub(crate) capture: Inputs,
    _copies: Option<(Pinned, Pinned)>,
}

impl Judging {
    /// Reads the sealed targets file that `inputs.targets` names and seals a copy of it for each arm.
    pub(crate) fn of(inputs: &Inputs) -> Result<Self, String> {
        let Some(targets) = &inputs.targets else {
            return Ok(Self {
                none: inputs.clone(),
                capture: inputs.clone(),
                _copies: None,
            });
        };
        let failed = |error: std::io::Error| format!("the targets file: {:?}", error.kind());
        let split = copies(&std::fs::read(targets).map_err(failed)?)?;
        let none = Pinned::of(&split.none).map_err(failed)?;
        let capture = Pinned::of(&split.capture).map_err(failed)?;
        let under = |copy: &Pinned| Inputs {
            targets: Some(copy.path()),
            ..inputs.clone()
        };
        Ok(Self {
            none: under(&none),
            capture: under(&capture),
            _copies: Some((none, capture)),
        })
    }
}

/// Publishes the capture tenure's samples file under the owner lock `sealing` and returns its digest. A failed write removes the file, unless another writer's entry stands at its name.
pub(super) fn published_capture(sealing: Option<&OwnerLock>, text: &str) -> Option<String> {
    let held = binding::held_state(sealing?);
    match state::publish(&held, CAPTURE_SAMPLES, text.as_bytes()) {
        Ok(()) => Some(sha256_of(text.as_bytes())),
        Err(error) => {
            if !state::replaced(&error) {
                let _ = state::remove(&held, CAPTURE_SAMPLES);
            }
            None
        }
    }
}

/// Publishes a whole capture samples file and frees its text ahead of the judge runs, as the cell's `shed` frees the arm "none"'s: the judge reads the published file, and what the run reads of `captured` behind this holds no text. A samples file with a phase open is not published and keeps its text.
pub(super) fn shed_capture(sealing: Option<&OwnerLock>, captured: &mut Captured) -> Option<String> {
    if !captured.samples.whole() {
        return None;
    }
    let digest = published_capture(sealing, captured.samples.text());
    captured.samples = Samples::bounded(0);
    digest
}

/// Removes the capture samples that an earlier run left in the held state directory `held`, with that run's record and samples. An entry at the name that is no regular file is another writer's: it stays, and the run is refused there.
pub(super) fn stale(held: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(held.join(CAPTURE_SAMPLES)) {
        Ok(entry) if entry.is_file() => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Ok(_) => return Err(format!("{CAPTURE_SAMPLES}: no regular file")),
        Err(error) => return Err(format!("{CAPTURE_SAMPLES}: {:?}", error.kind())),
    }
    state::remove(held, CAPTURE_SAMPLES)
        .map_err(|error| format!("{CAPTURE_SAMPLES}: {:?}", error.kind()))
}

/// Whether the input at `path` stands at or below the name the run publishes the capture samples under in `state`, or that name with the suffix `.tmp`: by the entry of any level of the path as given, so a link at the name counts where it stands, or by where the path leads through links. Each path is resolved at its deepest standing directory, with the rest of the path below it. The cell's own check of the inputs reserves the names its run writes, and this name is none of them.
pub(super) fn reserved(state: &Path, path: &Path) -> bool {
    fn resolved(path: &Path) -> PathBuf {
        let standing = |above: &Path| {
            let here = above.as_os_str().is_empty();
            let real = std::fs::canonicalize(if here { Path::new(".") } else { above }).ok()?;
            Some(real.join(path.strip_prefix(above).ok()?))
        };
        (path.ancestors().find_map(standing)).unwrap_or_else(|| path.to_owned())
    }
    let state = resolved(state);
    let own = |entry: &Path| {
        let first = (entry.strip_prefix(&state).ok()).and_then(|below| below.components().next());
        (first.and_then(|first| first.as_os_str().to_str()))
            .is_some_and(|name| name.strip_suffix(".tmp").unwrap_or(name) == CAPTURE_SAMPLES)
    };
    let entry = |level: &Path| Some(resolved(level.parent()?).join(level.file_name()?));
    own(&resolved(path)) || (path.ancestors().filter_map(entry)).any(|entry| own(&entry))
}

/// The variable of the first input path that [`reserved`] holds of the run's state directory. The targets path is read from `var`, since the checked inputs name the sealed copy in its place.
pub(super) fn reserved_input(
    var: &dyn Fn(&str) -> Option<std::ffi::OsString>,
    inputs: &Inputs,
) -> Option<&'static str> {
    let targets = var("KESTRIKE_CELL_TARGETS").map(PathBuf::from);
    let given = [
        ("KESTRIKE_CELL_WC_MANIFEST", Some(&inputs.wc_manifest)),
        ("KESTRIKE_CELL_WORKLOAD", Some(&inputs.workload)),
        ("KESTRIKE_CELL_TOOLS", Some(&inputs.tools)),
        ("KESTRIKE_CELL_TOP", Some(&inputs.top)),
        ("KESTRIKE_CELL_TARGETS", targets.as_ref()),
        ("KESTRIKE_CELL_SHAPE", inputs.shape.as_ref()),
    ];
    let held = |(name, path): &(&'static str, Option<&PathBuf>)| {
        path.is_some_and(|path| reserved(&inputs.state, path))
            .then_some(*name)
    };
    given.iter().find_map(held)
}

/// Hands back a device whose bind this run did not complete. A run that holds no record of its bind hands nothing back.
pub(super) fn unwound(
    device: &Device,
    standing: Standing,
    binder: &dyn Steps,
    limit_us: u64,
) -> Result<String, String> {
    handed_back(standing, |wrote| {
        let Some(whole) = held_to(device.step, device.bound.as_ref(), wrote) else {
            let unheld = "measure holds no record of its bind: it handed nothing back, and the binding stands for stop";
            return Err(unheld.to_owned());
        };
        let serial = handed_serial(&device.serial, wrote);
        release(serial, Some(whole), binder, || limit_us)
    })
}

/// The relay of the judge for one span's samples file: hands `samples` to the measure judge with `inputs`, the judge inputs of its caller's arm, and returns the judge's lines of the measures in `names`, each under its target's name with `suffix` added, or what refused the run. The capture arm passes its own inputs of a [`Judging`], [`CAPTURED`] and [`SUFFIX`].
pub(crate) fn relayed(
    (inputs, tools): (&Inputs, &Tools),
    kind: &str,
    samples: &Path,
    clock: Clock<'_>,
    (names, suffix): (&[&str], &str),
) -> Result<Vec<String>, String> {
    let judged = judged((inputs, tools), kind, samples, clock);
    judged.map(|lines| renamed(&lines, kind, (names, suffix)))
}

/// The capture arm's lines of a run whose arm "none" was judged: the three renamed lines of the capture samples' judge run, or what refused them. `None` where the capture arm does not stand or its samples file was not published.
fn capture_lines(
    (judging, tools): (&Judging, &Tools),
    kind: &str,
    (captured, digest): (&Captured, Option<&str>),
    clock: Clock<'_>,
) -> Option<Result<Vec<String>, String>> {
    if !captured.stands() || digest.is_none() {
        return None;
    }
    let samples = judging.capture.state.join(CAPTURE_SAMPLES);
    let arm = (&judging.capture, tools);
    Some(relayed(arm, kind, &samples, clock, (&CAPTURED, SUFFIX)))
}

/// What the end of a run judges with: the run's inputs and kind, the pinned tools, the owner lock the samples files were published under, the run's limit and the workload's open-loop rate.
pub(super) struct End<'e> {
    pub(super) inputs: &'e Inputs,
    pub(super) kind: &'e str,
    pub(super) tools: &'e Result<Tools, String>,
    pub(super) sealing: Option<&'e OwnerLock>,
    pub(super) limit_us: u64,
    pub(super) rate: u64,
}

impl End<'_> {
    /// The run's end from both arms. The cell's own end decides the exit and the arm "none"'s lines from `ran`, `released` and `provenance`, and runs the judge over the first samples file. Where that judge returned its lines and `capture` stands with its samples file published, the judge runs over the capture samples as well, between the same two checks of the state directory. `capture`'s record goes into `RECORD` whatever the run's end.
    pub(super) fn judged(
        &self,
        ran: Result<&Ran, String>,
        capture: Option<(&Captured, Option<&str>)>,
        released: Released,
        provenance: Provenance,
    ) -> Ended {
        let (inputs, limit_us) = (self.inputs, self.limit_us);
        let (kept, install_run) = (provenance.samples_sha256.is_some(), provenance.install_run);
        let samples = inputs.state.join(SAMPLES);
        let (mut now, mut after) = (clock_us, clock_us);
        let mut capture_judged = None;
        let judge = || {
            let judge = || {
                let tools = self.tools.as_ref().map_err(Clone::clone)?;
                let judging = Judging::of(inputs)?;
                binding::state_held(self.sealing, &inputs.state)?;
                let clock: Clock<'_> = (&mut now, limit_us);
                let lines = judged((&judging.none, tools), self.kind, &samples, clock)?;
                if let Some(arm) = capture {
                    let clock: Clock<'_> = (&mut now, limit_us);
                    capture_judged = capture_lines((&judging, tools), self.kind, arm, clock);
                }
                binding::state_held(self.sealing, &inputs.state)?;
                tools.unchanged((&mut now, limit_us)).map(|()| lines)
            };
            guarded(kept, judge, &mut after, limit_us)
        };
        let ended = ended((inputs, self.kind), ran, released, judge, provenance);
        let Some((captured, digest)) = capture else {
            return ended;
        };
        let judged = capture_judged.as_ref();
        let record = record(captured, digest, judged, self.rate);
        let lines = judged.and_then(|judged| judged.as_ref().ok());
        amended(
            ended,
            lines.map_or(&[][..], Vec::as_slice),
            record,
            install_run,
        )
    }
}

/// `command` holds the lines SPDK and DPDK log, and each line the run sends through `said`, until the run returns.
fn command(var: &dyn Fn(&str) -> Option<std::ffi::OsString>) -> i32 {
    // SAFETY: The installing thread has exclusive access to SPDK's log callback and DPDK's log stream during callback installation.
    let held = unsafe { HeldLog::begin() };
    let exit = queued(|| measured(var));
    drop(held);
    exit
}

/// The kind's steps for a run of the workload kind `word`, or exit 2 with the refusal and the usage text.
pub(super) fn gate(
    var: &dyn Fn(&str) -> Option<std::ffi::OsString>,
    host: Host,
    state: &Path,
    word: &str,
) -> Result<Io2, i32> {
    admitted(var, host, state, word).map_err(|reason| usage(&reason))
}

/// The workload file's bytes, read again behind the input check, where they parse to the workload that check read.
pub(super) fn reread(inputs: &Inputs, workload: &Workload) -> Result<Vec<u8>, String> {
    let changed = || "KESTRIKE_CELL_WORKLOAD: the file changed behind the input check".to_owned();
    let bytes = regular(&inputs.workload).map_err(|_| changed())?;
    let again = Workload::parse(&bytes).map_err(|_| changed())?;
    match format!("{again:?}") == format!("{workload:?}") {
        true => Ok(bytes),
        false => Err(changed()),
    }
}

fn measured(var: &dyn Fn(&str) -> Option<std::ffi::OsString>) -> i32 {
    if let Err(reason) = limits_as_errors().and_then(|()| children_awaited()) {
        return usage(&reason);
    }
    let checked = match checked(var) {
        Ok(checked) => checked,
        Err(reason) => return usage(&reason),
    };
    let targets_sha256 = checked.targets_sha256().map(str::to_owned);
    // The sealed copy of the targets file stays with `checked` until the run's end.
    let Checked {
        inputs,
        workload,
        plan,
        executable_sha256,
        tools,
        shape,
        cpus,
        step,
        hugepages,
        ..
    } = checked;
    if step.is_some() {
        return usage("KESTRIKE_CELL_STEP: this entry takes no step gate");
    }
    if let Some(name) = reserved_input(var, &inputs) {
        return usage(name);
    }
    let limit_us = plan.limit_us;
    let bytes = match reread(&inputs, &workload) {
        Ok(bytes) => bytes,
        Err(reason) => return usage(&reason),
    };
    let host = Host::system();
    // SAFETY: The `geteuid` contract permits an unconditional call.
    if unsafe { libc::geteuid() } != 0 || !host.in_initial_pid_namespace().is_ok_and(|own| own) {
        return usage("measure runs as root in the host's PID namespace");
    }
    let binder = match gate(var, host, &inputs.state, &workload.kind) {
        Ok(binder) => binder,
        Err(status) => return status,
    };
    let manifest = Manifest::read(&inputs.wc_manifest, 0);
    if let Err(reason) = settled(&inputs.state, 0) {
        return usage(&reason);
    }
    let Admitted { device, lock, left } = match admit(&inputs.base(), 0, |lock| {
        device(&inputs.base(), &binder, lock)
    }) {
        Ok(admitted) => admitted,
        Err(reason) => return usage(&reason),
    };
    // Subsequent state-directory operations use the directory held by the admission lock.
    let inputs = Inputs {
        state: lock.0.state_dir().to_owned(),
        ..inputs
    };
    let workload_sha256 = sha256_of(&bytes);
    let mut provenance = Provenance {
        executable_sha256: Some(executable_sha256),
        tools_sha256: (tools.as_ref().ok()).map(|tools| tools.sha256().to_owned()),
        workload_sha256: workload_sha256.clone(),
        wc_manifest_sha256: (manifest.as_ref().ok()).map(|manifest| manifest.sha256().to_owned()),
        samples_sha256: None,
        targets_sha256,
        load_start: load(),
        load_end: None,
        limit_reached: false,
        teardown: None,
        unstopped: false,
        install_run: warm_cycle::install_run(),
        io: None,
        shape,
        cpus,
        generator: Value::Null,
        hugepages,
    };
    let mut now = clock_us;
    let mut custody: Option<OwnerLock> = None;
    let mut capture: Option<Captured> = None;
    let unbound = |why: String, standing: Standing| Concluded {
        ran: Err(why),
        released: unwound(&device, standing, &binder, limit_us),
        teardown: None,
        unstopped: false,
        unproven: false,
    };
    let Concluded {
        ran,
        released,
        teardown,
        unstopped,
        unproven,
    } = match begun(&binding::held_state(&lock), &device, left)
        .and_then(|()| {
            stale(&binding::held_state(&lock)).map_err(|why| (why, standing_of(device.step)))
        })
        .and_then(|()| timely(&mut now, limit_us, &device, lock))
        .and_then(|lock| {
            let tools = runnable(&tools, device.step)?;
            let manifest = approved(&manifest, device.step)?;
            let clock: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut now, limit_us);
            let binding = bind(&device, manifest, &binder, lock, clock, &inputs.base())?;
            Ok((binding, tools))
        }) {
        Ok((binding, tools)) => {
            let tape = taped(
                (&inputs, tools),
                (&workload.kind, &workload_sha256),
                (workload.tape_rows(), workload.tape_bytes()),
                (&mut now, limit_us),
            );
            let tape = tape.and_then(|tape| tools.unchanged((&mut now, limit_us)).map(|()| tape));
            let ran = staged(tape, &mut now, limit_us, |tape| {
                let plan = workload.sized(&plan, tape).map_err(Untenured::refused)?;
                let of = Tenures {
                    state: &inputs.state,
                    binding: &binding,
                    shape: &plan.shape,
                    scope: (&inputs.run, inputs.cycle),
                    limit_us: plan.limit_us,
                    boot: &device.boot,
                    binder: &binder,
                };
                let generated = &mut provenance.generator;
                let run = |volume: &mut Volume<'_, '_>| {
                    let capture = captured(volume, &inputs.state, &plan, tape, clock_us);
                    let none = volume
                        .benched(|bench| gated(bench, &inputs.state, &plan, tape, clock_us, None));
                    let (buffer, seed) = (plan.shape.values().buffer_bytes, tape.header().seed);
                    let clock: Clock<'_> = (&mut clock_us, plan.limit_us);
                    *generated = generator(&none.samples, buffer, seed, clock);
                    Arms { capture, none }
                };
                tenured(
                    &of,
                    &mut provenance.io,
                    &mut custody,
                    run,
                    Arms::last_session,
                )
            });
            let ran = ran.map(|(arms, stopped)| {
                capture = Some(arms.capture);
                (arms.none, stopped)
            });
            concluded(ran, || {
                release(&device.serial, Some(&binding), &binder, || limit_us)
            })
        }
        Err((why, standing)) => unbound(why, standing),
    };
    (provenance.teardown, provenance.unstopped) = (teardown, unstopped);
    let (sealing, digest) = match &ran {
        Ok(ran) => published(&inputs.state, ran.samples.text(), custody),
        Err(_) => (
            custody.or_else(|| OwnerLock::acquire(&inputs.state).ok()),
            None,
        ),
    };
    provenance.samples_sha256 = digest;
    let capture_sha256 =
        (capture.as_mut()).and_then(|captured| shed_capture(sealing.as_ref(), captured));
    let ran = ran.map(shed);
    provenance.load_end = load();
    provenance.limit_reached = !inside(clock_us(), limit_us);
    let end = End {
        inputs: &inputs,
        kind: &workload.kind,
        tools: &tools,
        sealing: sealing.as_ref(),
        limit_us,
        rate: plan.rate,
    };
    let arm = (capture.as_ref()).map(|captured| (captured, capture_sha256.as_deref()));
    let ended = end.judged(
        ran.as_ref().map_err(Clone::clone),
        arm,
        released,
        provenance,
    );
    let locked = sealing.is_some();
    let sealed_in = sealing_inputs(&inputs, sealing.as_ref());
    let hold = || {
        if unproven {
            let boot = || Some(device.boot.clone());
            mark_written(&sealed_in.state, boot, || std::thread::sleep(MARK_PAUSE));
        }
    };
    let exit = finished_held(&sealed_in, ended, locked, &mut Printed, hold);
    parted(sealing, unstopped);
    exit
}

/// The standing that a refusal ahead of the bind leaves, by the step the mappings file asks of the bind.
pub(super) fn standing_of(step: Binding) -> Standing {
    match step {
        Binding::Reuse => Standing::Unrestored,
        Binding::Bind => Standing::None,
        Binding::RemoveThenBind | Binding::Refuse => Standing::Stale,
    }
}

/// The measured run on a bound Multi-Attach io2 volume; it ends the process with the command's status, since libtest's own failure status is 101.
#[test]
#[ignore = "needs a cell: root, a disposable Multi-Attach io2 volume that is bound or bindable, a state directory of this cell alone and the KESTRIKE_CELL_* variables of the usage text"]
fn measure() {
    said::entered();
    std::process::exit(command(&|name| std::env::var_os(name)));
}
