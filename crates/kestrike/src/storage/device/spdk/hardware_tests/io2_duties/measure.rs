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
//!   refuses the next bind. A volume counts as handed back only where the kernel's read behind the release returned the
//!   whole block: the release states a short or a failed read as a label, and a run under such a label is not whole.
//! - ROW-OR-EXIT-1: a run exits with 0 only where it selected the row, sealed its `RECORD` and wrote each of its lines.
//!   Every other end behind the bind exits with 1. `RECORD` is written ahead of its seal and of the lines, so it states
//!   what the run selected and why, and claims neither its own seal nor the delivery of a line: a seal that fails amends
//!   it to exit 1 where it still can, an output that fails leaves it as it stood, and the command's exit status alone
//!   states the delivery. A run with no lock to publish under seals no `RECORD` in the directory.
//! - ONE-CALL: the judge reads the workload file and the sealed copy of the samples, and no targets file, in a run of any
//!   class. A candidate's run reads the targets file for its own row alone, and is refused ahead of the bind where the
//!   file holds none, since a row's id that a run printed ahead of its append is refused for good.

use std::ffi::OsString;
use std::path::Path;

use serde_json::{Value, json};

use super::super::cell::binding::{self, Binder, HeldLog, Host, Manifest, OwnerLock};
use super::super::cell::commands::lifecycle;
use super::super::cell::inputs::{Base, Inputs, USAGE};
use super::super::cell::measure::{
    Admitted, Checked, Device, FREE_PAGES, MARK_PAUSE, Standing, Stopped, Untenured, WHOLE_READ,
    admit, approved, begun, bind, checked, clock_us, finished_held, inside, mark_written, parted,
    queued, regular, runnable, sealing_inputs, settled, staged, state_rule, timely,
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
use super::super::io2::cell_form::device;
use super::super::io2::measure::{
    AdmittedDir, class_admitted, load, reread, serial_named, unwound,
};
use super::super::io2::relay::clipped;
use super::super::io2::stand::{Volume, tenured};
use super::super::io2::tenure::identity as numbers;
use super::bound::{Asked, LOCAL_RECORD, spanned};
use super::hit::Left;
use super::host_form;
use super::record::{Built, record};
use super::rows::{ROWS, copy_of, id};
use super::sizing::{Plan, RECORD as SHAPE};
use crate::storage::os::HugepageSize;
use crate::storage::warm_cycle;

/// The variable that names the volume's serial.
pub(super) const SERIAL: &str = "KESTRIKE_CELL_ADMITTED_SERIAL";

/// What `RECORD` states of the limits of its own word, each under the name of what it limits: what the command cannot
/// establish by itself, so that a reader takes it from elsewhere.
const LIMITS: [&str; 5] = [
    "delivery: this record is written ahead of its seal and of the delivery of the run's lines, and states what the run selected: the command's exit status alone states that the lines were written",
    "commit: the id is the caller's word, and the command compares no source revision with it: executable_sha256 states the bytes that ran",
    "workload: the run is held to the file that its caller named, whose digest workload_sha256 states, and to no sealed workload of the kind",
    "mark: behind a tenure that was refused with its stop marked and that handed no lock back, the boot's mark is written through the state directory's name, which can lead to another directory than the admitted one by then",
    "row: the row is a percentile over every hit of a span that qualified as a span, by the share of its time that the storage showed under a pass: no hit is shown by itself to have met a pass",
];

/// The cell's variables that this entry takes a value of, each by its name behind `KESTRIKE_CELL_`.
const TAKEN: [&str; 16] = [
    "ADMITTED_SERIAL",
    "BYTES",
    "CLASS",
    "COMMIT",
    "CYCLE",
    "DEVICE",
    "HUGEPAGES",
    "LIMIT_S",
    "RUN",
    "SEED",
    "STATE",
    "TARGETS",
    "TOOLS",
    "TOP",
    "WC_MANIFEST",
    "WORKLOAD",
];

/// The cell's variables that this entry takes no value of: each name that the cell's own usage text states, in the tree
/// that the module is built in, but for the ones of [`TAKEN`]. A caller that sets one asks for a step gate, a shape, an
/// end, a compare, a clock, a count of fills in flight or a volume's rates, and this entry runs a shape and a load of its
/// own with no phases, on an owner that states no rate. It would neither honor the request nor say so, so it refuses
/// it. The names are read from the usage text and held in no list of this module: a control that the cell gains is
/// refused here until the entry takes it.
pub(super) fn untaken() -> Vec<&'static str> {
    const PREFIX: &str = "KESTRIKE_CELL_";
    let named = |byte: u8| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_';
    let mut names = Vec::new();
    for (at, _) in USAGE.match_indices(PREFIX) {
        let rest = &USAGE[at..];
        let end = rest.bytes().position(|byte| !named(byte));
        let name = &rest[..end.unwrap_or(rest.len())];
        let short = &name[PREFIX.len()..];
        if !short.is_empty() && !TAKEN.contains(&short) && !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// What stands behind the cell's usage text where this entry refuses its variables.
const NOTE: &str = "\
The shared usage text names the case of kind ebs. This entry measures a workload of kind io2 on one Multi-Attach
io2 volume, which it binds as that text's volume: run its own ignored case in place of the case that text names:
  <test executable> --ignored --exact storage::device::spdk::hardware_tests::io2_duties::measure::measure --nocapture
It takes that text's variables with these differences:
  KESTRIKE_CELL_ADMITTED_SERIAL is required: the run writes the volume and removes an earlier run's store, and a
  node's name can lead to another volume than the one its caller means.
  Each variable of that text that this entry takes no value of is refused, and the refusal's last line lists them:
  the entry runs a shape and a load of its own and has no phases, on an owner that states no rate.
  KESTRIKE_CELL_CLASS takes every class of that text but characterization, which is the raw volume's.
A run zeroes the prefix of the volume in which the cell's shape lays its metadata, with its root slots, and erases no
other part of it. It loads the workload's population through the owner's own datagram path, and times
the tape's steady gets of loaded keys against an owner whose duties run capture passes back to back. It prints one
line of a measure, io2.hit-latency-p99-duties-capture, with the lines LOAD and SHOWN ahead of it and one line SPAN
behind it, or none of the four. LOAD states the time between the two marks of the load's phase in the samples file,
and beside it the end of the load's last fill from the first of them. SHOWN states the longest time between the first
and the last answer of the storage that showed one capture: a distance between two answers, and no pass's length. The
row is a percentile over every hit of a span that the storage showed under a pass for 95 percent of its time or more:
no hit is shown by itself to have met a pass. The rule file
value-rules-io2-duties.md states what the row holds. The samples file is cell-samples, with the span as its phase
steady. An admitted run removes cell-record and cell-samples of an earlier run ahead of the bind.
The volume stays reserved behind a run, to the pair that every run of the kind's cell issues as.";

fn usage(why: &str) -> i32 {
    let refused = untaken().join(", ");
    said::said(format_args!(
        "measure: {why}\n{USAGE}\n{NOTE}\nRefused: {refused}."
    ));
    2
}

type Var<'v> = &'v dyn Fn(&str) -> Option<OsString>;

/// The serial of the volume that the run's caller means, where the variables ask for nothing that this entry takes no
/// value of. The serial is the first variable that a run reads. The io2 module's reading of it admits a run that names
/// none, and this entry refuses that run.
///
/// # Errors
///
/// The refusal by its variable's name.
pub(super) fn named(var: Var<'_>) -> Result<String, String> {
    let serial = serial_named(var)?.ok_or_else(|| {
        format!(
            "{SERIAL}: unset, and this run writes the volume at KESTRIKE_CELL_DEVICE: name the serial of the one it may write"
        )
    })?;
    match untaken().into_iter().find(|name| var(name).is_some()) {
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
    serial: String,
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
        // The first reading of the serial selects the volume. Each later reading of its variable, the input check's own
        // where the cell's check takes one, is held to it: a reading that differs is a contradiction, and the run admits
        // no volume on it, whatever else the input check says.
        let crossed = std::cell::Cell::new(false);
        let held = |name: &str| {
            let value = var(name);
            let same = value.as_deref().and_then(|value| value.to_str()) == Some(serial.as_str());
            crossed.set(crossed.get() || (name == SERIAL && !same));
            value
        };
        let checked = checked(&held);
        if crossed.get() {
            return Err(format!(
                "{SERIAL}: its readings differ, and the run admits a volume on one serial alone"
            ));
        }
        let checked = checked?;
        class_admitted(&checked.inputs.class)?;
        reserved(&checked.inputs)?;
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

/// Holds the inputs of a run off the one name in the state directory that the module writes beside the cell's own: the
/// tenure's host-local record. The cell's input check reserves the names that the cell keeps there. An input at this
/// name, or below it, would be read by the input check and by the tape's tool and then replaced by the record ahead of
/// the judge. The check compares the path as it is spelled and as the file system resolves it. A hard link and a second
/// mount of the directory reach the name by a path that neither spelling shows.
///
/// # Errors
///
/// The refusal by the input's variable.
pub(super) fn reserved(inputs: &Inputs) -> Result<(), String> {
    let own = inputs.state.join(LOCAL_RECORD);
    let real = std::fs::canonicalize(&inputs.state).map(|state| state.join(LOCAL_RECORD));
    let given = [
        ("WC_MANIFEST", Some(&inputs.wc_manifest)),
        ("WORKLOAD", Some(&inputs.workload)),
        ("TOOLS", Some(&inputs.tools)),
        ("TOP", Some(&inputs.top)),
        ("TARGETS", inputs.targets.as_ref()),
    ];
    for (name, path) in given {
        let Some(path) = path else { continue };
        let resolved = std::fs::canonicalize(path);
        let aliased = match (&real, &resolved) {
            (Ok(real), Ok(resolved)) => resolved.starts_with(real),
            _ => false,
        };
        if path.starts_with(&own) || aliased {
            return Err(format!(
                "KESTRIKE_CELL_{name}: {}: a path at or below the name of the host-local record that the run writes in the state directory",
                path.display()
            ));
        }
    }
    Ok(())
}

/// The probe of the run's device under the owner lock, held to `serial`, the one that the run's caller named: the cell's
/// probe refuses a volume of another serial.
pub(super) fn probe<'p>(
    serial: &'p str,
    inputs: &'p Inputs,
    steps: &'p Io2,
) -> impl FnOnce(&OwnerLock) -> Result<Device, String> + 'p {
    move |lock| device(Some(serial), inputs, steps, lock)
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
        && [RECORD, SAMPLES].into_iter().all(absent)
}

/// The span that a run timed with the plan of its tenure, or why it timed none.
type Timed = Result<(Left, Plan), String>;

/// What a run has behind its bind and its tenure, for its end.
pub(super) struct Behind {
    pub(super) ran: Timed,
    pub(super) released: Released,
    /// What the tenure's teardown left undone, and none where it left nothing or none was owed.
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
            Err(refused) => {
                // A refusal names a teardown only where it carries what one left undone: one ahead of the bind owed none.
                let plain = match refused.is_marked() {
                    true => Untenured::marked(refused.why().to_owned()),
                    false => Untenured::refused(refused.why().to_owned()),
                };
                let undone = (refused != plain).then(|| format!("{refused:?}"));
                (Err(refused.why().to_owned()), undone, refused.is_marked())
            }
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

/// The digests, the figures and the values that `RECORD` states of a run beside its span.
pub(super) struct Stated {
    pub(super) executable_sha256: String,
    pub(super) workload_sha256: String,
    pub(super) manifest_sha256: Option<String>,
    pub(super) targets_sha256: Option<String>,
    pub(super) load_start: Option<String>,
    pub(super) cpus: Cpus,
    pub(super) hugepages: Option<Value>,
}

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
    /// Publishes the samples, has the judge read their sealed copy where the span stands and the run is whole behind it,
    /// and returns the run's lines with its `RECORD`. A run is whole where the volume was handed back, by a release whose
    /// kernel read is whole, and the teardown left nothing undone. The judge's run holds itself to the run's limit. A span
    /// that stands and that the judge did not read states why, by the run's own cause: the teardown, the release, the
    /// kernel's read behind it or the samples' publication. Samples whose header states another run, kind, seed or
    /// workload than this end holds are neither published nor judged.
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
        let unread = |label: &&String| label.as_str() != WHOLE_READ;
        let read = |label| format!("the kernel's read of the released volume: {label}");
        let unwhole = (teardown.as_ref().map(|what| format!("teardown: {what}")))
            .or_else(|| (released.as_ref().err()).map(|why| format!("release: {why}")))
            .or_else(|| released.as_ref().ok().filter(unread).map(read));
        let copy = (ran.as_ref()).map(|(left, _)| {
            let text = left.samples.text();
            match self.foreign(text, &stated.workload_sha256) {
                Some(another) => Err(another),
                None => self.published(text),
            }
        });
        // The judge's run over the sealed copy, or why no judge ran.
        let judged = (ran.as_ref()).zip(copy.as_ref()).map(|((left, _), copy)| {
            if let Some(word) = left.span.withheld() {
                return Err(format!("the span stands for no row: {word}"));
            }
            if let Some(unwhole) = &unwhole {
                return Err(unwhole.clone());
            }
            Ok(self.judged(copy.as_ref().map_err(Clone::clone)?))
        });
        let printed = match (&ran, &judged) {
            (Some((left, _)), Some(Ok(Ok(lines)))) => left.span.lines(self.kind, lines).ok(),
            _ => None,
        };
        let install_run = warm_cycle::install_run();
        let exit = i32::from(printed.is_none());
        let sha256 = (copy.as_ref())
            .and_then(|copy| copy.as_ref().ok())
            .map(Pinned::sha256);
        let lengths = (ran.as_ref()).map(|(left, _)| left.span.lengths(self.kind));
        let duties = ran.map(|(left, plan)| {
            let judged = match &judged {
                Some(Ok(judged)) => Ok(judged),
                Some(Err(cause)) => Err(cause.as_str()),
                None => Err("no samples"),
            };
            let span = left.span.json_by(self.kind, sha256, judged);
            let built = Built {
                commit: &self.inputs.commit,
                install_run,
            };
            record(vec![span], (&plan, left.used, left.waits), built)
        });
        let limit_reached = printed.is_none() && !inside(clock_us(), self.limit_us);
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
            "limits": LIMITS,
            "exit": exit,
        });
        let measures = printed.map_or(Vec::new(), |[row, beside]| {
            let [load, pass] = lengths.unwrap_or_default();
            vec![load, pass, membered(&row, install_run), beside]
        });
        Ended {
            exit,
            measures,
            record,
        }
    }

    /// Why the samples of `text` are not this run's: the first member of their header that states another run, kind, seed
    /// or workload than the run's end holds, the workload by the digest of the file that the run read. Samples whose
    /// first line reads as no header are of no run.
    fn foreign(&self, text: &str, workload_sha256: &str) -> Option<String> {
        let header = text.lines().next();
        let header = header.and_then(|line| serde_json::from_str::<Value>(line).ok());
        let own = json!({
            "run": self.inputs.run,
            "kind": self.kind,
            "seed": self.inputs.seed,
            "workload_sha256": workload_sha256,
        });
        let differs = |member: &&str| {
            let stated = header.as_ref().map(|header| &header[*member]);
            stated != Some(&own[*member])
        };
        let member = ["run", "kind", "seed", "workload_sha256"];
        let member = member.into_iter().find(differs)?;
        Some(format!("samples: the header's {member} is not the run's"))
    }

    /// Seals a copy of `text` and publishes `text` as the run's samples file. A run judges no samples without that copy.
    ///
    /// # Errors
    ///
    /// The text names what kept the samples back: no lock to publish under, the seal of the copy, or the publication. A
    /// publication that fails behind its writer's rename can leave `text` at the samples' name, and the run then states
    /// no digest of it.
    fn published(&self, text: &str) -> Result<Pinned, String> {
        let unlocked =
            "samples: no lock of a directory that states the run and holds none of its outputs";
        let held = binding::held_state(self.publishing.ok_or(unlocked)?);
        let kept =
            |what: &str, error: std::io::Error| format!("samples: {what}: {:?}", error.kind());
        let copy = Pinned::of(text.as_bytes()).map_err(|error| kept("the sealed copy", error))?;
        state::publish(&held, SAMPLES, text.as_bytes())
            .map_err(|error| kept("the publication", error))?;
        Ok(copy)
    }

    /// The lines of the one judge run, over the workload file and `copy`.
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

/// The pages of 2 MiB that the host holds free, beside those that the plan's arena and the stand's own map together, whose
/// bytes `arenas` states in that order, each rounded up by itself, and beside the share of pages that the run's caller
/// stated for the cell, where it stated one. The environment draws from the same pages and is not counted here. No arena
/// is made smaller to fit. The run holds its arenas to it ahead of its tenure, states the figures in its start line
/// `HUGEPAGES` and in `RECORD`, and refuses on a host that cannot map both.
///
/// # Errors
///
/// Both figures, where the two arenas map more pages than the share or than the host holds free, or the host's count
/// that did not read.
pub(super) fn mapped(
    arenas: [usize; 2],
    share: Option<u64>,
    free: Option<u64>,
) -> Result<Value, String> {
    let [plan, stand] = arenas.map(|bytes| bytes.div_ceil(HugepageSize::TwoMiB.bytes()) as u64);
    let asked = plan + stand;
    if let Some(share) = share.filter(|share| asked > *share) {
        return Err(format!(
            "hugepages: the plan's arena and the stand's map {asked} pages of 2 MiB, above the share of {share}"
        ));
    }
    let free = free.ok_or("hugepages: the host's count of free pages of 2 MiB does not read")?;
    if free < asked {
        return Err(format!(
            "hugepages: {free} free pages of 2 MiB, fewer than the {asked} that the plan's arena and the stand's map"
        ));
    }
    Ok(json!({"free": free, "asked": asked, "plan": plan, "stand": stand, "share": share}))
}

/// The host's count of free pages of 2 MiB, and none where its file does not read as a count.
fn free_pages() -> Option<u64> {
    let count = std::fs::read_to_string(FREE_PAGES).ok()?;
    let count = count.strip_suffix('\n').unwrap_or(&count);
    let plain = count == "0" || !count.starts_with('0');
    let digits = !count.is_empty() && count.bytes().all(|byte| byte.is_ascii_digit());
    (plain && digits).then(|| count.parse().ok()).flatten()
}

/// Runs the measure with the lines that it says on the error stream queued, and with SPDK's and DPDK's logs held where
/// the hold of them is granted, and writes those when the run returns. The queue is of what the run says of itself: its
/// lines of a measure and its `RECORD` go to standard output as the run ends, ahead of that, and through no queue. The
/// hold of the native logs can be refused, and a buffer of it that is full takes no further line, so no line of a log
/// is promised.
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
    let entered =
        settled(&inputs.state, 0).and_then(|()| entered(&base, 0, probe(&serial, &inputs, &steps)));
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
    let mut stated = Stated {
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
    let mut mapping = None;
    let bound = begun(&binding::held_state(&lock), &device, left)
        .and_then(|()| timely(&mut now, limit_us, &device, lock))
        .and_then(|lock| {
            let tools = runnable(&tools, device.step)?;
            let manifest = approved(&manifest, device.step)?;
            let clock: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut now, limit_us);
            let binding = bind(&device, manifest, &steps, lock, clock, &inputs.base())?;
            Ok((binding, tools))
        });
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
                // The host's free pages are held to the run's arenas ahead of the tenure: on a host that cannot map
                // them the run maps none, zeroes nothing and writes nothing to the volume.
                let pages = (asked.arenas())
                    .and_then(|arenas| mapped(arenas, inputs.hugepages, free_pages()))
                    .map_err(Untenured::refused)?;
                said::said(format_args!("HUGEPAGES {pages}"));
                mapping = Some(pages);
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
                let (left, stopped) = tenured(
                    &of,
                    &mut None,
                    &mut custody,
                    directory.as_ref(),
                    run,
                    |_| None,
                )?;
                let ran = (left.map(|left| (left, asked.plan))).map_err(|cut| cut.what);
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
    // The figures of the run's own check of its arenas stand in the place of the input check's, which read another shape.
    if mapping.is_some() {
        stated.hugepages = mapping;
    }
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
    // Where the stop is marked and the run holds no lock, neither the tenure's nor one taken again, the mark goes through
    // the state directory's name, and nothing here holds that name to the admitted directory: `RECORD` states that limit.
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
