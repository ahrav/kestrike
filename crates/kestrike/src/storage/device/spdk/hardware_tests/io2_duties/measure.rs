//! The measure case of the rows of the duties' tenure, on the kind's cell: one bound Multi-Attach io2 volume, one tape of
//! the kind's sealed workload, and one tenure whose own duties run the capture pass.
//!
//! Invariants:
//!
//! - NAMED-VOLUME: a run states the serial of the volume that it may write. A run that states none ends with exit 2 ahead
//!   of every other read of its variables, and one that states another volume's ends at the probe, ahead of the identity
//!   record, the bind and every write to the volume.
//! - ONE-RUN: the run holds the guard that the io2 module's measure takes on the state directory and the cell's lifecycle
//!   lock, both from ahead of its admission to its end, so no other command of the cell changes the directory meanwhile.
//! - OWN-DIRECTORY: the bind, the tenure, the release and the publications act in the directory that the guard holds. The
//!   run publishes under a lock taken again through the guard, where that directory still states the run and holds none
//!   of its outputs.
//! - RELEASED: the release runs behind every end of a tenure whose driver's stop is proven. Behind an unproven one
//!   nothing is released: the environment and the arena stay, the lock stays with the process, and the boot's mark
//!   refuses the next bind.
//! - ROW-OR-EXIT-1: a run ends with exit 0 where it printed a row, of either span. Every other end behind the bind prints
//!   no line of a measure. `RECORD` states of each span whether its row was printed, and why not.
//! - SPANS-APART: each span has its own samples file, its own run of the judge and its own word. So a fill span that was
//!   cut or voided takes no line from the hit span.
//! - ONE-CALL: for one span the judge reads the workload file and the sealed copy of that span's samples, and no targets
//!   file, in a run of any class. A candidate's run reads the targets file for the measure's own rows alone, and is refused
//!   ahead of the bind where the file lacks one, since a row's id that a run printed ahead of its append is refused for
//!   good.

use std::ffi::OsString;
use std::path::Path;

use serde_json::{Value, json};

use super::super::cell::binding::{self, Binder, HeldLog, Host, Manifest, OwnerLock};
use super::super::cell::commands::lifecycle;
use super::super::cell::inputs::{Base, Inputs, USAGE};
use super::super::cell::measure::{
    Admitted, Checked, Device, MARK_PAUSE, Reads, Standing, Stopped, Untenured, admit, approved,
    begun, bind, checked, clock_us, device, finished_held, inside, mark_written, parted, queued,
    regular, runnable, sealing_inputs, settled, staged, state_rule, timely,
};
use super::super::cell::owner::Cpus;
use super::super::cell::record::{Ended, IDENTITY, RECORD, Released, SAMPLES, identity, membered};
use super::super::cell::said;
use super::super::cell::shape::Record;
use super::super::cell::state;
use super::super::cell::tools::{
    Pinned, Printed, Tools, children_awaited, judged, limits_as_errors, sha256_of, taped,
};
use super::super::io2::admission::{Io2, admitted};
use super::super::io2::measure::{AdmittedDir, class_admitted, load, reread, standing_of, unwound};
use super::super::io2::relay::clipped;
use super::super::io2::stand::{Volume, tenured};
use super::super::io2::tenure::identity as numbers;
use super::bound::{Asked, spanned};
use super::fill::{FillLeft, working};
use super::hit::Left;
use super::host_form;
use super::record::{Built, record};
use super::rows::{ROWS, copy_of, id};
use super::sizing::{Plan, RECORD as SHAPE};
use crate::storage::warm_cycle;

/// The samples file of the fill span, under a name that the cell reserves for a second samples file of a run.
pub(super) const FILL_SAMPLES: &str = "cell-samples-capture";
/// The variable that names the volume's serial.
pub(super) const SERIAL: &str = "KESTRIKE_CELL_ADMITTED_SERIAL";
/// The cell's variables that this entry takes no value of: it runs its own shape, and it has no phases to step or to end
/// early, and one compare and one clock.
const UNTAKEN: [&str; 5] = [
    "KESTRIKE_CELL_STEP",
    "KESTRIKE_CELL_SHAPE",
    "KESTRIKE_CELL_END",
    "KESTRIKE_CELL_COMPARE",
    "KESTRIKE_CELL_CLOCK",
];

/// What stands behind the cell's usage text where this entry refuses its variables.
const NOTE: &str = "\
The shared usage text names the case of kind ebs. This entry measures a workload of kind io2 on one Multi-Attach
io2 volume, which it binds as that text's volume: run its own ignored case in place of the case that text names:
  <test executable> --ignored --exact storage::device::spdk::hardware_tests::io2_duties::measure::measure --nocapture
It takes that text's variables with these differences:
  KESTRIKE_CELL_ADMITTED_SERIAL is required: the run writes the volume and removes an earlier run's store, and a
  node's name can lead to another volume than the one its caller means.
  KESTRIKE_CELL_STEP, KESTRIKE_CELL_SHAPE, KESTRIKE_CELL_END, KESTRIKE_CELL_COMPARE and KESTRIKE_CELL_CLOCK are
  refused: the entry runs a shape of its own and has no phases.
  KESTRIKE_CELL_CLASS takes every class of that text but characterization, which is the raw volume's.
A run zeroes the volume's metadata, loads the workload's population through the owner's own datagram path, and times
two spans against an owner whose duties run capture passes back to back: the tape's steady gets of loaded keys, and
behind them the whole steady tape, whose gets of other keys miss and are answered by fills. For the first it prints
one line of a measure, io2.hit-latency-p99-duties-capture, and one line SPAN beside it, or neither. For the second it
prints io2.fill-latency-p99-duties-capture with a line SPAN and a line LOG, or none of them. The rule file
value-rules-io2-duties.md states what the rows hold. The samples files are cell-samples and cell-samples-capture, each
with its span as the phase steady. An admitted run removes both and cell-record of an earlier run ahead of the bind.
The volume stays reserved behind a run, to the pair that every run of the kind's cell issues as.";

fn usage(why: &str) -> i32 {
    said::said(format_args!("measure: {why}\n{USAGE}\n{NOTE}"));
    2
}

type Var<'v> = &'v dyn Fn(&str) -> Option<OsString>;

/// The serial of the volume that the run's caller means, where the variables ask for nothing that this entry takes no
/// value of. The serial is the first variable that a run reads.
///
/// # Errors
///
/// The refusal by its variable's name.
pub(super) fn named(var: Var<'_>) -> Result<OsString, String> {
    let serial = var(SERIAL).ok_or_else(|| {
        format!(
            "{SERIAL}: unset, and this run writes the volume at KESTRIKE_CELL_DEVICE: name the serial of the one it may write"
        )
    })?;
    match UNTAKEN.into_iter().find(|name| var(name).is_some()) {
        Some(name) => Err(format!("{name}: this entry takes no value of it")),
        None => Ok(serial),
    }
}

/// Holds the targets file `targets` of a candidate's run to a row of each of the measure's ids under `kind`.
///
/// # Errors
///
/// The refusal by the file's variable.
pub(super) fn targeted(targets: &[u8], kind: &str) -> Result<(), String> {
    let refused = |why: String| format!("KESTRIKE_CELL_TARGETS: {why}");
    for row in ROWS {
        let copy = copy_of(targets, &[row]).map_err(refused)?;
        let copy: Value =
            serde_json::from_slice(&copy).map_err(|error| refused(error.to_string()))?;
        let held = copy["targets"].as_array().map_or(0, Vec::len);
        if copy["kind"] != kind || held != 1 {
            let id = id(kind, row);
            return Err(refused(format!(
                "no row {id}: a candidate's run prints no id ahead of its append"
            )));
        }
    }
    Ok(())
}

/// A run's inputs, read with no lock taken and nothing written.
pub(super) struct Entry {
    serial: OsString,
    checked: Checked,
    /// The workload file's bytes, which the tape's tool and the judge read as well.
    workload: Vec<u8>,
}

impl Entry {
    /// # Errors
    ///
    /// The first refusal, by its variable's name.
    pub(super) fn read(var: Var<'_>) -> Result<Self, String> {
        let serial = named(var)?;
        let first = var("KESTRIKE_CELL_WORKLOAD").and_then(|path| regular(Path::new(&path)).ok());
        Self::over((serial, first), checked(var)?)
    }

    /// The entry of a run whose variables passed the cell's input check as `checked`. `first` is the workload file as it read
    /// ahead of that check.
    ///
    /// # Errors
    ///
    /// The first refusal of this entry's own, by its variable's name.
    pub(super) fn over(
        (serial, first): (OsString, Option<Vec<u8>>),
        checked: Checked,
    ) -> Result<Self, String> {
        class_admitted(&checked.inputs.class)?;
        let workload = reread(&checked.inputs, &checked.workload, first.as_deref())?;
        if let Some(targets) = &checked.inputs.targets {
            let unread =
                |error: std::io::Error| format!("KESTRIKE_CELL_TARGETS: {:?}", error.kind());
            targeted(
                &std::fs::read(targets).map_err(unread)?,
                &checked.workload.kind,
            )?;
        }
        Ok(Self {
            serial,
            checked,
            workload,
        })
    }
}

/// The cell's probe of the run's volume, held to `serial`, the one that the caller named. It writes nothing.
///
/// # Errors
///
/// The probe's refusal, or the one of a volume of another serial.
pub(super) fn probed(
    serial: &OsString,
    base: &Base,
    kind: &dyn Reads,
    lock: &OwnerLock,
) -> Result<Device, String> {
    let device = device(base, kind, lock)?;
    match *serial == *device.serial {
        true => Ok(device),
        false => Err(format!(
            "the volume's serial reads {:?}, and {SERIAL} names another",
            device.serial
        )),
    }
}

/// A run in its state directory: the guard and the lifecycle lock, which it holds to its end, and the cell's admission
/// under both.
pub(super) struct Entered {
    pub(super) guard: AdmittedDir,
    pub(super) cycle: std::fs::File,
    pub(super) admitted: Admitted,
    /// The run's identity line, which the directory states from the admission on.
    pub(super) line: String,
}

/// Enters the state directory of `base`, whose owner is `owner`, with `probe` as the read of the run's device. The cell's
/// admission acts through the guard's descriptor, and `probe` runs only where the directory's name still leads there.
///
/// # Errors
///
/// The refusal by its variable's name. The run wrote no identity then, or the cell's admission says so.
pub(super) fn entered(
    base: &Base,
    owner: u32,
    probe: impl FnOnce(&OwnerLock) -> Result<Device, String>,
) -> Result<Entered, String> {
    let stated = |why: String| format!("KESTRIKE_CELL_STATE: {why}");
    let guard = AdmittedDir::at(&base.state)?;
    let through = Base {
        state: guard.held().join("."),
        ..base.clone()
    };
    state_rule(&through.state, owner).map_err(stated)?;
    let cycle = lifecycle(&guard.held())
        .map_err(|error| stated(format!("the lifecycle lock: {:?}", error.kind())))?;
    let admitted = admit(&through, owner, |lock| {
        binding::state_held(Some(lock), &base.state)?;
        probe(lock)
    })?;
    let line = identity(base, &admitted.device.serial, &admitted.device.namespace);
    Ok(Entered {
        guard,
        cycle,
        admitted,
        line,
    })
}

/// The owner lock taken again behind a tenure that gave its own back, through the guard's descriptor, where the state
/// directory's name still leads to the guarded directory.
pub(super) fn retaken(state: &Path, guard: &AdmittedDir) -> Option<OwnerLock> {
    let lock = OwnerLock::acquire(&guard.held()).ok()?;
    binding::state_held(Some(&lock), state).ok()?;
    (numbers(&lock)? == guard.identity()?).then_some(lock)
}

/// Whether the directory that `lock` holds states the run of `line` and holds none of the run's outputs, so that a
/// publication under it replaces nothing that another run wrote.
pub(super) fn vacant(lock: &OwnerLock, line: &str) -> bool {
    let held = binding::held_state(lock);
    let stated = state::read_bounded(&held, IDENTITY, line.len());
    let absent = |name: &str| {
        let entry = std::fs::symlink_metadata(held.join(name));
        entry.is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
    };
    matches!(stated, Ok(Some(stated)) if stated == line.as_bytes())
        && [RECORD, SAMPLES, FILL_SAMPLES].into_iter().all(absent)
}

/// Removes the fill span's samples of an earlier run from the held state directory `held`, behind the cell's retirement of
/// that run's other files.
///
/// # Errors
///
/// The text names the file and the error.
pub(super) fn retired(held: &Path) -> Result<(), String> {
    let removed = state::remove(held, FILL_SAMPLES);
    removed.map_err(|error| format!("{FILL_SAMPLES}: {:?}", error.kind()))
}

/// Why a run ends ahead of its tenure, with what stands of its bind.
type Unbound = (String, Standing);
/// A clock with the run's limit on it.
type Limited<'c> = (&'c mut dyn FnMut() -> Option<u64>, u64);

/// Takes an admitted run to its bind: the sweep of an earlier run's outputs from the state directory that `lock` holds, the
/// limit, the tools and the manifest, and behind all of them the call of `bind` under that lock. A run that one of them
/// refuses makes no such call.
///
/// # Errors
///
/// The first refusal, or `bind`'s own.
pub(super) fn to_the_bind<'t, B>(
    (device, left, lock): (&Device, Option<String>, OwnerLock),
    (tools, manifest): (&'t Result<Tools, String>, &Result<Manifest, String>),
    (now, limit_us): Limited<'_>,
    bind: impl FnOnce(&Manifest, OwnerLock, Limited<'_>) -> Result<B, Unbound>,
) -> Result<(B, &'t Tools), Unbound> {
    let held = binding::held_state(&lock);
    begun(&held, device, left)
        .and_then(|()| retired(&held).map_err(|why| (why, standing_of(device.step))))
        .and_then(|()| timely(&mut *now, limit_us, device, lock))
        .and_then(|lock| {
            let tools = runnable(tools, device.step)?;
            let manifest = approved(manifest, device.step)?;
            let binding = bind(manifest, lock, (now, limit_us))?;
            Ok((binding, tools))
        })
}

/// The two spans that a run timed with the plan of their tenure, or why it timed none.
type Timed = Result<((Left, FillLeft), Plan), String>;

/// What a run has behind its bind and its tenure, for its end.
pub(super) struct Behind {
    pub(super) ran: Timed,
    pub(super) released: Released,
    /// What the tenure's teardown left undone.
    pub(super) teardown: Option<String>,
    /// The driver's stop is unproven, so nothing was released and the owner lock stays with the process.
    pub(super) unstopped: bool,
}

impl Behind {
    /// The end of a tenure over a bound volume, with `release` as the release of that volume. It runs behind every end
    /// but an unproven stop.
    pub(super) fn of(
        ran: Result<(Timed, Stopped), Untenured>,
        release: impl FnOnce() -> Released,
    ) -> Self {
        let (ran, teardown, unstopped) = match ran {
            Ok((ran, Stopped::Clean)) => (ran, None, false),
            Ok((ran, Stopped::Unfinished(what))) => (ran, Some(what), false),
            Ok((ran, Stopped::Unproven(what))) => (ran, Some(what), true),
            Err(refused) => (
                Err(refused.why().to_owned()),
                Some(format!("{refused:?}")),
                refused.is_marked(),
            ),
        };
        let released = match unstopped {
            true => Err("no release behind an unproven driver stop".to_owned()),
            false => release(),
        };
        Self {
            ran,
            released,
            teardown,
            unstopped,
        }
    }
}

/// The digests, the figures and the values that `RECORD` states of a run beside its spans.
pub(super) struct Stated {
    pub(super) executable_sha256: String,
    pub(super) workload_sha256: String,
    pub(super) manifest_sha256: Option<String>,
    pub(super) targets_sha256: Option<String>,
    pub(super) load_start: Option<String>,
    pub(super) cpus: Cpus,
    pub(super) hugepages: Option<Value>,
}

/// What a run of the judge gave: its lines, or the text of its refusal.
type Judged = Result<Vec<String>, String>;
/// The lines that a span prints of the judge's, or the word of why it prints none.
type Lines<'l> = &'l dyn Fn(&[String]) -> Result<Vec<String>, &'static str>;
/// The member of `RECORD` of a span whose samples have the digest of the first argument.
type Member<'l> = &'l dyn Fn(Option<&str>, Option<&Judged>) -> Value;

/// The end of a run, over the lock that it publishes under.
pub(super) struct End<'e> {
    pub(super) inputs: &'e Inputs,
    pub(super) kind: &'e str,
    pub(super) tools: &'e Result<Tools, String>,
    /// The lock of a directory that states the run and holds none of its outputs.
    pub(super) publishing: Option<&'e OwnerLock>,
    pub(super) limit_us: u64,
}

impl End<'_> {
    /// Publishes the samples of each span, has the judge read their sealed copy where that span stands and the run is
    /// whole behind it, and returns the run's lines with its `RECORD`. A run is whole where the volume was handed back and
    /// the teardown left nothing undone. Each run of the judge holds itself to the run's limit.
    pub(super) fn ended(&self, behind: Behind, stated: Stated) -> Ended {
        let Behind {
            ran,
            released,
            teardown,
            unstopped,
        } = behind;
        let (cut, ran) = match ran {
            Ok(ran) => (None, Some(ran)),
            Err(why) => (Some(why), None),
        };
        let whole = released.is_ok() && teardown.is_none();
        let install_run = warm_cycle::install_run();
        let (mut measures, mut rows) = (Vec::new(), 0);
        let duties = ran.map(|((hit, fill), plan)| {
            let (kind, span) = (self.kind, &hit.span);
            let (hits, stated) = self.span(
                (SAMPLES, hit.samples.text()),
                whole && span.withheld().is_none(),
                &|judged| span.lines(kind, judged).map(Vec::from),
                &|sha256, judged| span.json(kind, sha256, judged),
            );
            let span = &fill.span;
            let (fills, filled) = self.span(
                (FILL_SAMPLES, fill.samples.text()),
                whole && span.withheld().is_none(),
                &|judged| span.lines(kind, judged).map(Vec::from),
                &|sha256, judged| span.json(kind, sha256, judged),
            );
            for mut lines in [hits, fills].into_iter().flatten() {
                rows += 1;
                lines[0] = membered(&lines[0], install_run);
                measures.extend(lines);
            }
            let built = Built {
                commit: &self.inputs.commit,
                install_run,
            };
            let used = hit.used.max(fill.used);
            let mut duties = record(vec![stated, filled], (&plan, used, hit.waits), built);
            duties["working"]["suffix_log"] = working();
            duties
        });
        let exit = i32::from(rows == 0);
        let limit_reached = rows < ROWS.len() && !inside(clock_us(), self.limit_us);
        let clip = |text: &String| clipped(text).to_owned();
        let record = json!({
            "form": 1,
            "measure": "duties",
            "run": self.inputs.run,
            "cycle": self.inputs.cycle,
            "kind": self.kind,
            "seed": self.inputs.seed,
            "class": self.inputs.class,
            "commit": self.inputs.commit,
            "executable_sha256": stated.executable_sha256,
            "tools_sha256": self.tools.as_ref().ok().map(Tools::sha256),
            "rustc": env!("KESTRIKE_RUSTC_VERSION"),
            "load_start": stated.load_start,
            "load_end": load(),
            "workload_sha256": stated.workload_sha256,
            "wc_manifest_sha256": stated.manifest_sha256,
            "targets_sha256": stated.targets_sha256,
            "shape": Record::parse(SHAPE.as_bytes()).ok().map(|shape| shape.json()),
            "cpus": {
                "owner": stated.cpus.owner(),
                "recovery": stated.cpus.recovery().len(),
            },
            "hugepages": stated.hugepages,
            "duties": duties,
            "cut": cut.as_ref().map(clip),
            "teardown": teardown.as_ref().map(clip),
            "unstopped": unstopped,
            "release": released.as_ref().err().map(clip),
            "kernel_read": released.as_ref().ok().map(clip),
            "limit_reached": limit_reached,
            "exit": exit,
        });
        Ended {
            exit,
            measures,
            record,
        }
    }

    /// Publishes one span's samples, `text` as the file `name`, and has the judge read their sealed copy where the span
    /// `stands`. Returns the span's lines of what the judge gave, where it prints any, and its member of `RECORD`.
    fn span(
        &self,
        (name, text): (&str, &str),
        stands: bool,
        lines: Lines<'_>,
        json: Member<'_>,
    ) -> (Option<Vec<String>>, Value) {
        let copy = self.published(name, text);
        let judged = copy
            .as_ref()
            .filter(|_| stands)
            .map(|copy| self.judged(copy));
        let given = judged.as_ref().and_then(|judged| judged.as_ref().ok());
        let printed = given.and_then(|given| lines(given).ok());
        let sha256 = copy.as_ref().map(Pinned::sha256);
        (printed, json(sha256, judged.as_ref()))
    }

    /// Seals a copy of `text` and publishes `text` as the samples file `name`. A run judges no samples without that copy.
    fn published(&self, name: &str, text: &str) -> Option<Pinned> {
        let held = binding::held_state(self.publishing?);
        let copy = Pinned::of(text.as_bytes()).ok()?;
        state::publish(&held, name, text.as_bytes()).ok()?;
        Some(copy)
    }

    /// The lines of one judge run, over the workload file and `copy`.
    ///
    /// # Errors
    ///
    /// The text names the refusal of the tools, of the state directory or of the judge, or the limit that passed.
    fn judged(&self, copy: &Pinned) -> Result<Vec<String>, String> {
        let tools = self.tools.as_ref().map_err(Clone::clone)?;
        let held = || binding::state_held(self.publishing, &self.inputs.state);
        held()?;
        let inputs = Inputs {
            targets: None,
            ..sealing_inputs(self.inputs, self.publishing)
        };
        let mut now = clock_us;
        let lines = judged(
            (&inputs, tools),
            self.kind,
            &copy.path(),
            (&mut now, self.limit_us),
        )?;
        held()?;
        tools.unchanged((&mut now, self.limit_us))?;
        match inside(clock_us(), self.limit_us) {
            true => Ok(lines),
            false => Err("the limit passed in the judge's run".to_owned()),
        }
    }
}

/// Holds each line of the run, and each line that SPDK and DPDK log, until the run returns.
fn command(var: Var<'_>) -> i32 {
    // SAFETY: The installing thread has exclusive access to SPDK's log callback and DPDK's log stream during callback
    // installation.
    let held = unsafe { HeldLog::begin() };
    let exit = queued(|| measured(var));
    drop(held);
    exit
}

fn measured(var: Var<'_>) -> i32 {
    let entry =
        (limits_as_errors().and_then(|()| children_awaited())).and_then(|()| Entry::read(var));
    let Entry {
        serial,
        checked,
        workload: bytes,
    } = match entry {
        Ok(entry) => entry,
        Err(reason) => return usage(&reason),
    };
    let targets_sha256 = checked.targets_sha256().map(str::to_owned);
    // The other members, the sealed copy of the targets file among them, stay with `checked` to the run's end.
    let Checked {
        inputs,
        workload,
        plan,
        executable_sha256,
        tools,
        cpus,
        hugepages,
        ..
    } = checked;
    let limit_us = plan.limit_us;
    let host = Host::system();
    // SAFETY: The `geteuid` contract permits an unconditional call.
    if unsafe { libc::geteuid() } != 0 || !host.in_initial_pid_namespace().is_ok_and(|own| own) {
        return usage("measure runs as root in the host's PID namespace");
    }
    let steps = match admitted(var, host.clone(), &inputs.state, &workload.kind) {
        Ok(steps) => steps,
        Err(reason) => return usage(&reason),
    };
    let manifest = Manifest::read(&inputs.wc_manifest, 0);
    let base = inputs.base();
    let entered = settled(&inputs.state, 0)
        .and_then(|()| entered(&base, 0, |lock| probed(&serial, &base, &steps, lock)));
    let Entered {
        guard,
        cycle,
        admitted: Admitted { device, lock, left },
        line,
    } = match entered {
        Ok(entered) => entered,
        Err(reason) => return usage(&reason),
    };
    // The bind, the tenure and the release go by the path that the admission's lock resolved.
    let inputs = Inputs {
        state: lock.0.state_dir().to_owned(),
        ..inputs
    };
    let steps = Io2::over(Binder::new(host, inputs.state.clone()));
    let stated = Stated {
        executable_sha256,
        workload_sha256: sha256_of(&bytes),
        manifest_sha256: manifest.as_ref().ok().map(|read| read.sha256().to_owned()),
        targets_sha256,
        load_start: load(),
        cpus,
        hugepages,
    };
    let mut now = clock_us;
    let mut custody = None;
    let bound = to_the_bind(
        (&device, left, lock),
        (&tools, &manifest),
        (&mut now, limit_us),
        |manifest, lock, clock| bind(&device, manifest, &steps, lock, clock, &inputs.base()),
    );
    let release = |standing| unwound(&device, standing, (&steps, &guard), limit_us);
    let behind = match bound {
        Ok((binding, tools)) => {
            let staging = Inputs {
                state: guard.held(),
                ..inputs.clone()
            };
            let tape = taped(
                (&staging, tools),
                (&workload.kind, &stated.workload_sha256),
                (workload.tape_rows(), workload.tape_bytes()),
                (&mut now, limit_us),
            );
            let tape = tape.and_then(|tape| tools.unchanged((&mut now, limit_us)).map(|()| tape));
            let ran = staged(tape, &mut now, limit_us, |tape| {
                let cell = workload.sized(&plan, tape).map_err(Untenured::refused)?;
                let asked = Asked::of(&cell, tape).map_err(Untenured::refused)?;
                let of = host_form::tenures(
                    (&inputs.state, guard.identity()),
                    (&binding, &asked.shape),
                    (&inputs.run, inputs.cycle),
                    (limit_us, &device.boot),
                    &steps,
                );
                let directory = std::fs::File::open(guard.held()).ok();
                let run = |volume: &mut Volume<'_, '_>| spanned(volume, &asked, &mut clock_us);
                // The tenure opens over a store of its own, which leaves with the next run's zeroing, so no session of
                // the stand's store is owed behind it.
                let (spans, stopped) = tenured(
                    &of,
                    &mut None,
                    &mut custody,
                    directory.as_ref(),
                    run,
                    |_| None,
                )?;
                let ran = (spans.map(|spans| (spans, asked.plan))).map_err(|cut| cut.what);
                Ok((ran, stopped))
            });
            // The release of a bind record that a run holds, held to the guarded directory and asked again while busy.
            Behind::of(ran, || release(Standing::Misbound(Box::new(binding))))
        }
        Err((why, standing)) => Behind {
            ran: Err(why),
            released: release(standing),
            teardown: None,
            unstopped: false,
        },
    };
    let unstopped = behind.unstopped;
    let sealing = custody.or_else(|| retaken(&inputs.state, &guard));
    let publishing = sealing.as_ref().filter(|lock| vacant(lock, &line));
    let end = End {
        inputs: &inputs,
        kind: &workload.kind,
        tools: &tools,
        publishing,
        limit_us,
    };
    let ended = end.ended(behind, stated);
    let sealed_in = sealing_inputs(&inputs, sealing.as_ref());
    let hold = || {
        if unstopped {
            let boot = || Some(device.boot.clone());
            mark_written(&sealed_in.state, boot, || std::thread::sleep(MARK_PAUSE));
        }
    };
    let locked = publishing.is_some();
    let exit = finished_held(&sealed_in, ended, locked, &mut Printed, hold);
    parted(sealing, unstopped);
    drop(cycle);
    exit
}

/// The measured run on a bound Multi-Attach io2 volume. It ends the process with the command's status, since libtest's
/// own failure status is 101.
#[test]
#[ignore = "needs a cell: root, a disposable Multi-Attach io2 volume that is bound or bindable and whose serial the run names, a state directory of this cell alone and the KESTRIKE_CELL_* variables of the usage text"]
fn measure() {
    said::entered();
    std::process::exit(command(&|name| std::env::var_os(name)));
}
