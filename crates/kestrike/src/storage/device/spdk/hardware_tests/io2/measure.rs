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
use super::relay::{CAPTURED, SUFFIX, Saturated, amended, copies, renamed};
use super::stand::{Volume, tenured};
use super::tenure::{Captured, captured, thread_cpu_us};
use crate::storage::warm_cycle;

/// The name of the capture tenure's samples file in the state directory.
pub(super) const CAPTURE_SAMPLES: &str = "cell-samples-capture";

const NOTE: &str = "\
The shared usage text names the case of kind ebs. This entry measures a workload of kind io2 on one Multi-Attach
io2 volume, which it binds as that text's volume: run its own ignored case in place of the case that text names:
  <test executable> --ignored --exact storage::device::spdk::hardware_tests::io2::measure::measure --nocapture
with that text's variables, less KESTRIKE_CELL_STEP, which this entry refuses, and under every class of that
text but characterization: that class is the raw volume's, and this entry measures the cache.
A run has two arms on one tape and one seed. The arm capture runs first, in a tenure of its own: a zeroing, a
cold open, a load of the same population, then the steady rows whose key lies below the population and the
saturation rows, with one capture pass in flight that publishes nothing: inside the two spans it writes its
checkpoint units no closer than one pace, and behind the saturation it writes the units left with no pace.
The arm none is that text's five phases. The capture tenure's samples file is cell-samples-capture in
the state directory: an input at or below that name there is refused as one at a name of that text's run is,
and an admitted run removes that file of an earlier run ahead of the bind and is refused where an entry that is
no regular file stands at the name. The judge runs on the first samples file, and behind its exit 0 on the
capture samples where the pass stood in flight for 95 percent or more of each capture span and released for
none of either, ran to its end with its cut proven intact, and the capture samples were published. Of that
run's lines the run relays those of hit-latency-p50, hit-latency-p99 and hit-throughput, each with -capture
behind its target's name, where that judge exited 0. With a targets file each judge run reads a copy of it
that holds the rows its arm measures and no other: for the arm none the rows of those three measures, of
fill-latency-p99 and of fill-throughput as they stand, and for the arm capture the rows of those three with
-capture behind them, with the suffix taken off.
RECORD's capture states the capture samples' digest, the tenure's open, each span's length with the
microseconds in flight and released, the requests it completed and the serving thread's processor microseconds,
the pass's units and pace and the microseconds of the poll that encoded its cut, and what kept the lines back:
the tenure's or the pass's cut and the capture judge's refusal, each null where there was none.
RECORD's arms states for each arm whether its lines were printed and, where not, one word of why;
first_recovered_hit and refill_time are the values of the arm none's lines of those names, or null; saturation
states the arm none's saturation span: the requests completed, its microseconds, and the serving thread's
processor microseconds between the readings inside it at which that clock was read, one each 10 ms.";

fn usage(why: &str) -> i32 {
    said::said(format_args!("measure: {why}\n{USAGE}\n{NOTE}"));
    2
}

pub(crate) fn load() -> Option<String> {
    let source = Path::new(LOAD_SOURCE);
    load_of(source.parent()?, source)
}

/// What a tenure's two arms left: the capture tenure, the five phases, and the five phases' saturation span.
pub(super) struct Arms {
    pub(super) capture: Captured,
    pub(super) none: Ran,
    pub(super) saturation: Option<Saturated>,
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

/// Publishes the capture tenure's samples file under the owner lock `sealing` and returns its digest. A failed write removes the file, unless another writer's entry stands at its name or at its staging name: a refusal ahead of the write (an entry at the name that is no regular file, a staging name that links another file) and a file replaced behind the write leave what stands there.
pub(super) fn published_capture(sealing: Option<&OwnerLock>, text: &str) -> Option<String> {
    let held = binding::held_state(sealing?);
    match state::publish(&held, CAPTURE_SAMPLES, text.as_bytes()) {
        Ok(()) => Some(sha256_of(text.as_bytes())),
        Err(error) => {
            let another = state::replaced(&error)
                || state::foreign_staging(&error)
                || error.kind() == std::io::ErrorKind::AlreadyExists;
            if !another {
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

/// Removes the capture samples that an earlier run left in the held state directory `held`; the cell's `begun` removes that run's record and samples one step ahead. An entry at the name that is no regular file is another writer's: it stays, and the run is refused there.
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

/// Whether the input at `path` stands at or below the name the run publishes the capture samples under in `state`, or that name with the suffix `.tmp`: by the entry of any level of the path as given, so a link at the name counts where it stands, by the entry of any level of a link's target that the path leads through, to forty links, or by where the path leads through links. Each path is resolved at its deepest standing directory, with the rest of the path below it. A path that leads through more links than that is held as reserved. The cell's own check of the inputs reserves the names its run writes, and this name is none of them.
pub(super) fn reserved(state: &Path, path: &Path) -> bool {
    fn resolved(path: &Path) -> PathBuf {
        let standing = |above: &Path| {
            let here = above.as_os_str().is_empty();
            let real = std::fs::canonicalize(if here { Path::new(".") } else { above }).ok()?;
            Some(real.join(path.strip_prefix(above).ok()?))
        };
        (path.ancestors().find_map(standing)).unwrap_or_else(|| path.to_owned())
    }
    fn walked(path: &Path, links: usize, own: &dyn Fn(&Path) -> bool) -> bool {
        let levels: Vec<&Path> = path.ancestors().collect();
        levels.into_iter().rev().any(|level| {
            let (Some(parent), Some(name)) = (level.parent(), level.file_name()) else {
                return false;
            };
            let parent = resolved(parent);
            let entry = parent.join(name);
            let Ok(target) = std::fs::read_link(&entry) else {
                return own(&entry);
            };
            let through = |fewer| walked(&parent.join(&target), fewer, own);
            own(&entry) || links.checked_sub(1).is_none_or(through)
        })
    }
    let state = resolved(state);
    let own = |entry: &Path| {
        let first = (entry.strip_prefix(&state).ok()).and_then(|below| below.components().next());
        (first.and_then(|first| first.as_os_str().to_str()))
            .is_some_and(|name| name.strip_suffix(".tmp").unwrap_or(name) == CAPTURE_SAMPLES)
    };
    own(&resolved(path)) || walked(path, 40, &own)
}

/// The classes this case runs under: every class of the cell but `characterization`. That class is the raw volume's, which the case `characterize` takes: a run of the cache recorded under it would stand as the kind's ceiling.
pub(crate) fn class_admitted(class: &str) -> Result<(), String> {
    match class {
        "characterization" => Err(
            "KESTRIKE_CELL_CLASS: the class characterization is the raw volume's, and this entry measures the cache"
                .to_owned(),
        ),
        _ => Ok(()),
    }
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

/// The device and inode numbers of the directory `lock` holds, read through the lock's own descriptor.
pub(crate) fn identity(lock: &OwnerLock) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let held = std::fs::metadata(binding::held_state(lock)).ok()?;
    Some((held.dev(), held.ino()))
}

/// The owner lock of the state directory at `state`, taken again by that name behind a tenure that released its own, where the directory it holds is the one the admission's lock held, `admitted`. Another directory at the name is left as it stands: the run then seals nothing, as a run that cannot take the lock does.
pub(crate) fn resealed(state: &Path, admitted: Option<(u64, u64)>) -> Option<OwnerLock> {
    let lock = OwnerLock::acquire(state).ok()?;
    (admitted.is_some() && identity(&lock) == admitted).then_some(lock)
}

/// Hands back a device whose bind this run did not complete. A run that holds no record of its bind hands nothing back.
pub(crate) fn unwound(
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

/// The relay of the judge for one samples file: hands `samples` to the measure judge with `inputs`, the judge inputs of its caller's arm, and returns the judge's lines of the measures in `names`, each under its target's name with `suffix` added, or what refused the run. `samples` is a whole samples file as the judge takes it: the header and the five phases in the judge's order, each phase its caller does not measure opened and closed with no row, as the capture tenure writes its own. The capture arm passes its own inputs of a [`Judging`], [`CAPTURED`] and [`SUFFIX`]. `suffix` holds the bytes of the judge's target names alone, lowercase letters, digits and hyphens: another byte is refused ahead of the judge's run, since the suffix goes into each line's quoted target.
pub(crate) fn relayed(
    (inputs, tools): (&Inputs, &Tools),
    kind: &str,
    samples: &Path,
    clock: Clock<'_>,
    (names, suffix): (&[&str], &str),
) -> Result<Vec<String>, String> {
    let named = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-';
    if !suffix.bytes().all(named) {
        return Err(format!(
            "the suffix {suffix:?} is no part of a target's name"
        ));
    }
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

/// The grain, in microseconds of the run's clock, at which the five phases' clock also reads the serving thread's processor clock.
pub(super) const CPU_GRAIN_US: u64 = 10_000;

/// The run's clock for the five phases, with the serving thread's processor time beside it. The five phases read their clock on the thread that polls their rig, and their spans are the cell's own, with no call of this module at a span's two readings. So a reading that lies [`CPU_GRAIN_US`] or more behind the last kept one also reads `cpu`, that thread's processor clock, and the pair is kept: one more call each grain, and none on the other readings.
pub(super) struct Metered<C, P> {
    clock: C,
    cpu: P,
    kept: Vec<(u64, u64)>,
    due_us: u64,
}

impl<C: FnMut() -> Option<u64>, P: FnMut() -> Option<u64>> Metered<C, P> {
    pub(super) fn over(clock: C, cpu: P) -> Self {
        Self {
            clock,
            cpu,
            kept: Vec::new(),
            due_us: 0,
        }
    }

    pub(super) fn reading(&mut self) -> Option<u64> {
        let at = (self.clock)()?;
        if at >= self.due_us {
            if let Some(cpu) = (self.cpu)() {
                self.kept.push((at, cpu));
            }
            self.due_us = at.saturating_add(CPU_GRAIN_US);
        }
        Some(at)
    }

    /// The processor microseconds between the first and the last kept reading inside `begin_us..=end_us`; `None` where fewer than two lie inside it.
    pub(super) fn between(&self, begin_us: u64, end_us: u64) -> Option<u64> {
        let inside = |(at, _): &&(u64, u64)| (begin_us..=end_us).contains(at);
        let first = self.kept.iter().find(inside)?;
        let last = self.kept.iter().rev().find(inside)?;
        (first.0 < last.0).then(|| last.1.saturating_sub(first.1))
    }
}

/// The arm "none"'s saturation span, from the five phases' samples and the processor time `cpu_between` gives for the span's two readings: the rows the span sampled, which are the requests it completed, and its microseconds. `None` where the samples hold no closed saturation span.
pub(super) fn saturated(
    samples: &Samples,
    cpu_between: impl FnOnce(u64, u64) -> Option<u64>,
) -> Option<Saturated> {
    let span = samples.spanned("saturation")?;
    let (open, close) = (
        "{\"phase\":\"saturation\",\"begin_us\":",
        "{\"phase\":\"saturation\",\"end_us\":",
    );
    let rows = (samples.text().lines())
        .skip_while(|line| !line.starts_with(open))
        .skip(1)
        .take_while(|line| !line.starts_with(close));
    Some(Saturated {
        completed: rows.count() as u64,
        length_us: span.end_us.saturating_sub(span.begin_us),
        cpu_us: cpu_between(span.begin_us, span.end_us),
        cpu_grain_us: CPU_GRAIN_US,
    })
}

/// What the end of a run judges with: the run's inputs and kind, the pinned tools, the owner lock the samples files were published under, the run's limit, the workload's open-loop rate and the arm "none"'s saturation span.
pub(super) struct End<'e> {
    pub(super) inputs: &'e Inputs,
    pub(super) kind: &'e str,
    pub(super) tools: &'e Result<Tools, String>,
    pub(super) sealing: Option<&'e OwnerLock>,
    pub(super) limit_us: u64,
    pub(super) rate: u64,
    pub(super) saturation: Option<Saturated>,
}

impl End<'_> {
    /// The run's end from both arms. The cell's own end decides the exit and the arm "none"'s lines from `ran`, `released` and `provenance`, and runs the judge over the first samples file between two checks of the state directory, with the tools' recheck behind it. Only behind an end with exit 0, and where `capture` stands with its samples file published, the judge runs over the capture samples as well, through [`End::capture_judged`]: a refusal of that run, a late end included, is the capture arm's alone and stands in `RECORD`'s `capture`. `capture`'s record goes into `RECORD` whatever the run's end.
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
        let mut judging = None;
        let judge = || {
            let judge = || {
                let tools = self.tools.as_ref().map_err(Clone::clone)?;
                let of = Judging::of(inputs)?;
                binding::state_held(self.sealing, &inputs.state)?;
                let clock: Clock<'_> = (&mut now, limit_us);
                let lines = judged((&of.none, tools), self.kind, &samples, clock)?;
                binding::state_held(self.sealing, &inputs.state)?;
                tools.unchanged((&mut now, limit_us))?;
                judging = Some(of);
                Ok(lines)
            };
            guarded(kept, judge, &mut after, limit_us)
        };
        let ended = ended((inputs, self.kind), ran, released, judge, provenance);
        let judged = match (ended.exit, &judging, self.tools, capture) {
            (0, Some(judging), Ok(tools), Some(arm)) => self.capture_judged((judging, tools), arm),
            _ => None,
        };
        amended(
            ended,
            capture,
            judged.as_ref(),
            (self.saturation, self.rate, install_run),
        )
    }

    /// The capture arm's judge run, behind an arm "none" whose own judge run and checks have ended: the lines of [`capture_lines`] where, behind that run, the state directory is still the held one, the tools are unchanged and the run's limit has not passed, and what refused them otherwise. The arm "none"'s verdict stands whatever this returns.
    fn capture_judged(
        &self,
        (judging, tools): (&Judging, &Tools),
        arm: (&Captured, Option<&str>),
    ) -> Option<Result<Vec<String>, String>> {
        let (inputs, limit_us) = (self.inputs, self.limit_us);
        let mut now = clock_us;
        let clock: Clock<'_> = (&mut now, limit_us);
        let lines = capture_lines((judging, tools), self.kind, arm, clock)?;
        Some(lines.and_then(|lines| {
            binding::state_held(self.sealing, &inputs.state)?;
            tools.unchanged((&mut now, limit_us))?;
            match inside(clock_us(), limit_us) {
                true => Ok(lines),
                false => Err("the limit passed in the capture samples' judge run".to_owned()),
            }
        }))
    }
}

/// `command` holds each line the run sends through `said` until the run returns. The lines SPDK and DPDK log are held until then as well, unless a stop mark's failed write sets them aside to the error stream earlier, while the process keeps the owner lock and writes the mark again.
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

/// The workload file's bytes, read again behind the input check, where they are the bytes `first` read ahead of that check and parse to the workload the check read. The parsed workload keeps less than the file holds (a miss share as whether it is nonzero, for one), and the tape is made from the file, so the two reads are held to each other byte for byte: the check's own read stood between them.
pub(crate) fn reread(
    inputs: &Inputs,
    workload: &Workload,
    first: Option<&[u8]>,
) -> Result<Vec<u8>, String> {
    let changed = || "KESTRIKE_CELL_WORKLOAD: the file changed around the input check".to_owned();
    let bytes = regular(&inputs.workload).map_err(|_| changed())?;
    let again = Workload::parse(&bytes).map_err(|_| changed())?;
    match first == Some(&bytes[..]) && format!("{again:?}") == format!("{workload:?}") {
        true => Ok(bytes),
        false => Err(changed()),
    }
}

/// The refusal of a run that names a step gate: the case takes none, and the variable is refused by its name ahead of the input check, which would build the gate from the variable's descriptors.
pub(crate) fn stepped(var: &dyn Fn(&str) -> Option<std::ffi::OsString>) -> Option<&'static str> {
    var("KESTRIKE_CELL_STEP").map(|_| "KESTRIKE_CELL_STEP: this entry takes no step gate")
}

fn measured(var: &dyn Fn(&str) -> Option<std::ffi::OsString>) -> i32 {
    if let Err(reason) = limits_as_errors().and_then(|()| children_awaited()) {
        return usage(&reason);
    }
    if let Some(refusal) = stepped(var) {
        return usage(refusal);
    }
    let first = var("KESTRIKE_CELL_WORKLOAD").and_then(|path| regular(Path::new(&path)).ok());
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
    if let Err(reason) = class_admitted(&inputs.class) {
        return usage(&reason);
    }
    if let Some(name) = reserved_input(var, &inputs) {
        return usage(name);
    }
    // A targets file that gives no copies is refused here, ahead of the bind, as the run's end would refuse it.
    if let Err(reason) = Judging::of(&inputs) {
        return usage(&format!("KESTRIKE_CELL_TARGETS: {reason}"));
    }
    let limit_us = plan.limit_us;
    let bytes = match reread(&inputs, &workload, first.as_deref()) {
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
    let admitted = identity(&lock);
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
    let mut saturation: Option<Saturated> = None;
    let unbound = |why: String, standing: Standing| Concluded {
        ran: Err(why),
        released: unwound(&device, standing, &binder, limit_us),
        teardown: None,
        unstopped: false,
        unproven: false,
    };
    // `begun` retires an earlier run's record and samples whatever it returns, so that run's capture samples go as well.
    let earlier = begun(&binding::held_state(&lock), &device, left);
    let stale = stale(&binding::held_state(&lock));
    let earlier = earlier.and(stale.map_err(|why| (why, standing_of(device.step))));
    let Concluded {
        ran,
        released,
        teardown,
        unstopped,
        unproven,
    } = match earlier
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
                    let mut metered = Metered::over(clock_us, thread_cpu_us);
                    let none = volume.benched(|bench| {
                        let clock = || metered.reading();
                        gated(bench, &inputs.state, &plan, tape, clock, None)
                    });
                    let between = |begin_us, end_us| metered.between(begin_us, end_us);
                    let saturation = saturated(&none.samples, between);
                    let (buffer, seed) = (plan.shape.values().buffer_bytes, tape.header().seed);
                    let clock: Clock<'_> = (&mut clock_us, plan.limit_us);
                    *generated = generator(&none.samples, buffer, seed, clock);
                    Arms {
                        capture,
                        none,
                        saturation,
                    }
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
                saturation = arms.saturation;
                (arms.none, stopped)
            });
            concluded(ran, || {
                release(&device.serial, Some(&binding), &binder, || limit_us)
            })
        }
        Err((why, standing)) => unbound(why, standing),
    };
    (provenance.teardown, provenance.unstopped) = (teardown, unstopped);
    // A tenure with every stop proven released its lock, so the lock is taken again by the name: the run seals only in the directory it was admitted in.
    let custody = custody.or_else(|| resealed(&inputs.state, admitted));
    let (sealing, digest) = match (&ran, custody) {
        (Ok(ran), Some(lock)) => published(&inputs.state, ran.samples.text(), Some(lock)),
        (_, custody) => (custody, None),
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
        saturation,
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
pub(crate) fn standing_of(step: Binding) -> Standing {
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
