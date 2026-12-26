//! The ignored case `measure` of the kind `io2`: the cell's measured run, with the capture tenure ahead of the five phases in the one tenure of the device's environment, a judge run over each arm's samples file and the capture arm's member in `RECORD`.
//!
//! The arm "none" runs through `phases::gated` over the cell's own bench, and its judge's lines are relayed as they are. The capture arm's lines are relayed only where [`Captured::stands`] holds; where it does not, or the capture samples' judge refuses, the run prints the arm "none" alone and `RECORD` states what kept the capture arm's lines back. The case takes no step gate.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::super::cell::binding::{self, Binder, HeldLog, Host, Manifest, OwnerLock, Recorded};
use super::super::cell::inputs::{Base, Inputs, USAGE, Workload};
use super::super::cell::measure::{
    Admitted, Checked, Concluded, Device, IDENTITY_UNSYNCED, MARK_PAUSE, Reads, Standing, Steps,
    Untenured, admit, approved, bind, checked, clock_us, collides, concluded, device,
    finished_held, generator, handed_back, handed_serial, held_to, inside, load_of, mark_written,
    marked, parted, queued, regular, release, retired, runnable, sealing_inputs, settled, shed,
    staged, state_rule, timely,
};
use super::super::cell::ops::{Op, Outcome};
use super::super::cell::phases::{PHASES, Ran, gated};
use super::super::cell::record::{
    self, Binding, Ended, LOAD_SOURCE, Provenance, Released, SAMPLES, ended,
};
use super::super::cell::said;
use super::super::cell::samples::Samples;
use super::super::cell::state;
use super::super::cell::tools::{
    Clock, Pinned, Printed, Tools, children_awaited, judged, limits_as_errors, sha256_of, taped,
};
use super::admission::{Io2, admitted};
use super::cell_form::{guarded, removed_as_read, tenures};
use super::relay::{
    CAPTURED, Copied, Driven, Owed, Phased, SUFFIX, Saturated, Windowed, amended, copy_of, owed_of,
    renamed,
};
use super::stand::{Volume, tenured};
use super::tenure::{Captured, Counted, captured, identity, thread_cpu_us};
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
no regular file stands at the name. An admitted run whose identity claim cannot be read, the entry at
cell-identity or at cell-identity.tmp in the state directory, is refused by KESTRIKE_CELL_STATE ahead of that
removal and of the bind, with exit 2. An admitted run that cannot read the entries at its three output names
behind that removal, cell-record, cell-samples and cell-samples-capture, is cut ahead of the bind: it binds
nothing, runs no arm, hands back what stands and ends with exit 1 and a RECORD whose cut states
KESTRIKE_CELL_STATE, that the entries at the run's output names were not read, and the kind of the read's
error, as NotADirectory; a name with no entry is read as absent and cuts no run. A run cut as
identity-unsynced where the state directory's identity record
is not read as the run's own removes no file of an earlier run, binds nothing, releases no binding that stands,
publishes nothing in that directory and ends with exit 1. An earlier record of the same run and cycle then
stays at its name, and the case judged reads the record that stands, whichever measure published it: a caller
takes its RESULT for a measure only where that measure exited 0 and its MEASURE and RECORD lines were captured.
A clearing of the state directory or of its identity record from outside the cell's commands during a run is
not guarded. Behind its admission a run reads the identity record and its identity claim once, behind the
tenure and ahead of the publication of its samples: a clearing ahead of that read withholds the run's own
output, while the run's tenure retires and zeroes in that directory, and a clearing of the identity record
behind that read withholds nothing. A clearing of the directory's other entries behind that read is not
guarded: the run still publishes both samples files and its record into that directory behind the read and
judges no samples without their sealed copy, so an entry cleared there can withhold the run's output.
Over the start form of the cell, whose own measure takes no lifecycle lock, the one guard is that an operator
runs one command at a time on a state directory.
Beside the checks of an input's spelling, a run compares the device and inode of each level of each input
path, and of each level of the target of a link the path leads through, with the reserved entries of the state
directory its owner lock holds and with every entry of the cell's device directory, /var/lib/kestrike-cell.
An input that is such an entry, lies below one or is reached through a link that is one is refused by its
variable with exit 2, whatever spelling leads there: a hard link, another mount of the state directory and a
link at a staging name read the same numbers. The check runs under the owner lock ahead of the device's read,
and again ahead of the removal of an earlier run's files. The reserved entries of the state directory are
cell-record, cell-samples, cell-samples-capture, cell-identity, mappings, cell-unstopped, cell-owner,
cell-owner-scope, cell-release, soak-store, soak-store.kept, soak-store.removed, soak-store.retiring and
soak-store.keeping, each also with .tmp behind
its name; mappings, mappings.tmp and bind.lock inside cell-release; every entry inside soak-store,
soak-store.kept and soak-store.removed, the store's records; and every entry whose name ahead of its
first dot is soak-store. An input with a level that cannot be read, otherwise than as a missing entry, or
whose path leads through more than forty links nested one in another, is refused by its variable as well. A
reserved entry that cannot be read, a device directory that stands and cannot be listed among them, refuses
the run by KESTRIKE_CELL_STATE.
Under its guard and ahead of every lock, a run compares each input in the same way with the entry at
bind.lock in the state directory, the owner lock's file: an input that is that entry or is reached through it
is refused by its variable with exit 2, with no lock taken and the entry's mode as it stood. In a candidate's
executor the lock's acquisition sets that file's mode to 0600; in the baseline's executor, over the start form
of the cell, it sets no mode on a lock file that stands. The run's admission takes that lock through the
guarded directory, so the admission's lock file is the entry the inputs were compared with, and a state path
that by then leads to another directory, or to none, refuses the run with that other directory as it stood;
the tenure behind the admission takes its owner lock by the path the admission's lock resolved, so a
directory put at that path between the two is not caught ahead of that lock, and the tenure is then refused.
The run's guard is a lock on cell-run.lock in the state directory, a file the run makes there with mode 0600
where none stands, opens with no link followed and leaves in place at its end. An entry at that name that is
no regular file of one name refuses the run by KESTRIKE_CELL_STATE, and an input that is that file or is
reached through it is refused by its variable with exit 2, as one at bind.lock is. A guard file that is
removed, moved or replaced while its run lives gives the next run of this entry a guard of its own: keep the
file in place while a run of this entry may live.
The judge runs on the first samples file, and behind its exit 0 on the
capture samples where the pass stood in flight for 95 percent or more of each capture span and released for
none of either, ran to its end with its cut proven intact, and the capture samples were published. Each judge
run reads a sealed copy of its samples file, the bytes whose digest RECORD states, and not the file at its name
in the state directory, which stays as the published copy. The capture
samples are published behind the arm none's verdict: what that publication takes of the command's limit, and
a failure of it, keeps the capture lines back and no line of the arm none. The capture arm's targets copy is
its own and is sealed behind the arm none's verdict, where the capture arm stands with its samples published:
what that seal takes of the command's limit, and a failure of it, keeps the capture lines back and no line of
the arm none. Of the capture samples' judge run the run relays the lines of hit-latency-p50, hit-latency-p99
and hit-throughput, each with -capture behind its target's name, where that judge exited 0. With a targets
file each judge run reads a copy of it
that holds the rows its arm measures and no other: for the arm none the rows of those three measures, of
fill-latency-p99 and of fill-throughput as they stand, and for the arm capture the rows of those three with
-capture behind them, with the suffix taken off. A copy above 1048576 bytes, the judge's bound of a targets
file, is refused ahead of its seal: the arm none's copy refuses the run ahead of the bind, and the capture
arm's copy keeps the capture lines back and no line of the arm none. A targets file whose kind is not the
workload's is refused ahead of the bind as well.
RECORD's capture states the capture samples' digest, the tenure's open, and each span: length_us, from the
span's opening reading to its end, with the microseconds the pass stood in flight and released; completed,
the rows the span sampled, and of them hits, refused and failed, the gets answered with a hit, refused and
failed; and cpu_us, the serving thread's processor microseconds between two reads of that thread's processor
clock that bracket the span's timed loop, the first behind the pass's open of the span, which follows the
span's opening reading, and the second behind the loop's return. A span of no length holds no share, and the
arm's lines are then withheld with the word share. capture's cut_span states the capture span that was cut,
or whose closing line the samples refused: phase, the span's name, completed, hits, refused and failed of
the rows it sampled up to there, which spans, a list of closed spans, does not hold, and hits_from_draining,
the cell's count of the span's hits that it delivered from the draining state up to the timed loop's return,
whatever cut the span, the unsampled rest of a batch that the cut ended among them: the count is at most hits
for a span that ran to its end, and a span cut inside a batch of ended gets can state more. cut_span is null
where each capture span that opened also closed.
capture also states the pass's units and pace and
encode_us, the microseconds between two readings of the tenure's clock, the last one ahead of the poll that
encoded the pass's cut and the first one behind it, and what kept the lines back: the tenure's or the pass's
cut and the capture judge's refusal, each null where there was none. The pass's ended states the pass's own
early end whatever cut names, a storage's refusal of the proof as capture-proof with its error among them,
and is null where the pass ended with its proof or its owner cut it with no early end of its own. A pass that
ended early at its unit N
over a volume that admits no unit command again, one that is lost or closed or whose metadata work ended,
states under the pass's ended capture-unit N: the volume admits no unit command. A tenure's cut goes ahead of
the pass's unit failure: cut states the step that cut the tenure where one did, and the pass's unit failure
only where no step of the tenure was cut.
RECORD's arms states for each arm whether its lines were printed and, where not, one word of why. Beside them
it states under targets the target ids of the lines the arm relayed, in their order, and under owed the ids of
the rows the arm owes: with no targets file the kind's word, a dot and each of the five names of the arm none,
and each of the three names of the arm capture with -capture behind it; with a targets file the ids of the
rows that the arm's sealed copy of the file holds, as the file spells them, and null where the run's end
sealed no copy of the arm for its judge. The arm none's copy of a targets file is sealed twice: at the
preflight, ahead of the bind, where a file that gives no copy refuses the command, and again at the judge
step, and owed states the ids of the judge step's seal alone. A run cut between the preflight's seal and the
judge step's seal states owed as null for both arms, though its preflight sealed the arm none's copy.
The lines that the arm none relays beside its rows in a run with no targets file stand among
its targets. arms states
what the run's end selected ahead of the final seal: a record whose unsynced or undelivered is not null, or
whose exit is not 0, delivered no whole output, whatever arms reads.
A run that ends with no lock to seal under, a standing mappings record behind a failed release among its
causes, prints unsynced as WouldBlock and publishes no record, so unsynced there names no holder of the lock;
the release's own failure stands under release.
RECORD's undelivered is null where the run's lines and RECORD were written to standard output. Where a write of
a line or of RECORD failed behind the record's publication, the command's status is 1 and the run replaces the
published record by one with exit 1, a measures of 0, a verdict of null and, under undelivered, the kind of
the error. It renames no file over the record's name and unlinks nothing by that name: it opens the entry
once, removes it only as the file whose bytes it read as the published record, and installs the amended
record only on a vacant name. An entry of other bytes, an entry that is no regular file and a name with no
entry stay as they stand, and so does an entry that another writer puts at the name behind the byte read,
ahead of the removal or between the removal and the install; one that arrives inside the removal, between its
check of the entry and its taking aside, is taken aside and returned to the name, and stays at the aside name,
a name of this process in the state directory, where its return fails. An entry of equal bytes that another
writer put there ahead of the read is not told from the run's own. Where the removal returned no error and the
amended record was not
installed, since an entry stood at the name by then or the install returned an error, the name holds that
entry, no record of the run, or the amended one where the error followed its link, and the
command says so in one line on its error stream. A record that the seal amended for a
failed publication states exit 1 and its unsynced already and stays as it stands, with undelivered null. A
regular file at the record's name that the run cannot read, or cannot take aside, stays as well: the removal
returns an error, the amended record is not installed over it, and the command says in one line on its error
stream that a record of exit 0 can stand at that name. It says that line wherever the removal returns an
error, the amended record is not installed and the name is not then read as vacant or as an entry that is no
regular file. Where the name is then read so, it says the line of a record that was removed and whose amended
record was not installed: behind a removal whose unlink ran and whose directory sync returned the error, and
for an entry that is no regular file, where the removal returns an error. A record of exit 0 also
stands where the process is ended between the record's publication and the end of this repair. The
cell's runner holds such a run to its exit status and its lines.
first_recovered_hit and refill_time are the values of the lines of those names among the lines the run took
from the arm none's judge, in seconds as that judge wrote them, or null where the run took no line of the
name: a run with a targets file states null for both, since the
arm none's copy of that file holds no row of either measure. A figure is stated only where its number restates
the judge's digits and lies at or below 2^32 seconds, the most the case judged takes of a record. A whole
number is stated as the judge wrote it. A figure with a point is
stated only where it is written in digits and one point alone, holds at most six
places behind its point once its trailing zeros are dropped, and is the shortest decimal of its double: one
that a double would round, of sixteen digits or more, is stated as null. A figure with a sign or an exponent,
a value that is no number, a whole number past 64 bits and a figure above 2^32 seconds are stated as null as
well. A value stated
is the judge's own: where the
restart holds no recovered hit inside its span, the judge's line reads the restart span's seconds, so a value
of first_recovered_hit does not by itself show a recovered hit.
RECORD's seen states for each of the two figures whether its event was seen, under first_recovered_hit and
refill_time: true where it was seen, false where the arm none's lines show that it was not, and null where the
run took no line that can show it, which is a run with a targets file, an end that took no line of that judge,
and a figure that the record does not restate. A recovered hit was seen where the first figure lies below the
workload's restart_span_s and was not where the figure equals it, so a hit that ends exactly at the span's end
reads as not seen; a figure above the span is no figure of that judge and reads null. The refill was seen where
the lines hold the line refill-time, which the judge prints only where the acknowledged fills hold every key of
the population, and was not where they hold no such line.
RECORD's saturation states the arm none's saturation span: completed, the rows the span sampled, which hold
each get that missed and the fill it queued; hits, refused and failed, the gets among those rows answered with
a hit, refused and failed; length_us, the span's microseconds; and cpu_us with cpu_window_us, the serving
thread's processor microseconds and the microseconds of the run's clock between the first and the last reading
inside the span at which that thread's processor clock was read. That clock is read only where the five
phases read their own, and no closer than cpu_grain_us, 10 ms, behind the reading kept before, so the grain is
the least spacing between two such readings and the window can lie short of the span by more than the grain:
pair cpu_us with cpu_window_us and never with length_us. Both are null where fewer than two such readings lie
inside the span.
RECORD's spans states each span of the arm none that closed, in the order of that text's five phases: phase,
the span's name; length_us, completed, hits, refused and failed as saturation states them, of the rows between
the span's opening line and its closing one in the arm's samples; and fills_refused and fills_failed, the fills
among those rows that the cache refused and that ended in an error. The samples hold no get of the load and of
the refill, so those two spans count fills alone. A run whose samples closed no span states an empty list.
capture's spans state no count of fills: a capture span sends none.
In either arm a get that ended mismatched, whose read handed off other bytes than the pattern's, is counted
with the failed gets of its span; the judge refuses that arm's samples file, and the run prints no line of
that arm.";

fn usage(why: &str) -> i32 {
    said::said(format_args!("measure: {why}\n{USAGE}\n{NOTE}"));
    2
}

/// The host's load averages as the cell's record states them at the run's start and at its end, read from the cell's own source of them; `None` where that source cannot be read.
pub(crate) fn load() -> Option<String> {
    let source = Path::new(LOAD_SOURCE);
    load_of(source.parent()?, source)
}

/// What a tenure's two arms left: the capture tenure, the five phases, and the five phases' saturation span and closed spans.
pub(super) struct Arms {
    pub(super) capture: Captured,
    pub(super) none: Ran,
    pub(super) saturation: Option<Saturated>,
    pub(super) spans: Vec<Phased>,
}

impl Arms {
    /// The last session an open of either arm took, which the store is advanced past behind the tenure.
    pub(super) fn last_session(&self) -> Option<u64> {
        let opens = (self.capture.open.iter()).chain(&self.none.opens);
        opens.filter_map(|open| open.session).max()
    }
}

/// The bound of a targets file's bytes, which is the bound of the cell's input files.
pub(super) const TARGETS_BYTES: u64 = 1 << 20;

/// The bytes of the targets file at `path`, which in a run is the cell's sealed copy, named by a link under `/proc`. The open follows that link and waits for no writer, the opened entry is held to a regular file, and the read ends at [`TARGETS_BYTES`]: a longer file is refused, as an entry that is no regular file is.
pub(super) fn targets_read(path: &Path) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    let refused = || std::io::Error::from(std::io::ErrorKind::InvalidData);
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(refused());
    }
    let mut bytes = Vec::new();
    file.take(TARGETS_BYTES + 1).read_to_end(&mut bytes)?;
    match bytes.len() as u64 > TARGETS_BYTES {
        true => Err(refused()),
        false => Ok(bytes),
    }
}

/// The seal of one arm's targets copy: a run seals with [`Pinned::of`].
pub(crate) type Seal<'s> = &'s dyn Fn(&[u8]) -> std::io::Result<Pinned>;

/// The inputs of the two judge runs. With a targets file the arm "none"'s inputs hold the path of that arm's sealed copy, which lives as long as this value, and the file's bytes stand here for the capture arm: [`capture_by`](Self::capture_by) makes that arm's copy of them and seals it, so a run writes and seals no row of the capture arm ahead of the arm "none"'s verdict, and what the copy and its seal take of the run's time, and a failure of either, are the capture arm's alone.
pub(crate) struct Judging {
    pub(crate) none: Inputs,
    /// The run's inputs as they were given, which the capture arm's inputs are made of.
    given: Inputs,
    /// The bytes of the targets file, which the capture arm's copy is made of where that arm's inputs are asked for; `None` in a run with no targets file.
    targets: Option<Vec<u8>>,
    /// The kind the targets file states at its root, which each arm's copy carries as the file spelled it; `None` in a run with no targets file.
    kind: Option<String>,
    /// The ids of the rows in the arm "none"'s sealed copy, as the targets file spells them; `None` in a run with no targets file.
    owed: Option<Vec<String>>,
    /// The ids of the rows in the capture arm's copy, as the targets file spells them, once [`capture_by`](Self::capture_by) has sealed that copy; empty until then, and in a run with no targets file.
    capture_owed: std::cell::OnceCell<Vec<String>>,
    _none: Option<Pinned>,
}

/// The capture arm's judge inputs with that arm's sealed targets copy, which lives as long as this value.
pub(crate) struct CaptureInputs {
    pub(crate) inputs: Inputs,
    _copy: Option<Pinned>,
}

/// Seals `copy`, one arm's rows of a targets file, with `seal`. A copy longer than [`TARGETS_BYTES`] is refused ahead of its seal, as a seal that failed is: the judge reads no longer file, so the bound is held on the copy itself, whatever its source's length.
pub(super) fn sealed(copy: &[u8], seal: Seal<'_>) -> Result<Pinned, String> {
    match copy.len() as u64 > TARGETS_BYTES {
        true => Err(format!(
            "the targets file: a copy of its rows above {TARGETS_BYTES} bytes"
        )),
        false => seal(copy).map_err(|error| format!("the targets file: {:?}", error.kind())),
    }
}

impl Judging {
    /// Reads the sealed targets file that `inputs.targets` names, makes the arm "none"'s copy of it and seals that copy.
    pub(crate) fn of(inputs: &Inputs) -> Result<Self, String> {
        Self::sealed_by(inputs, &Pinned::of)
    }

    /// [`of`](Self::of) with `seal` as the seal of the arm "none"'s copy. A failed read, a file that gives no copy, and a refused or failed seal of that copy ([`sealed`]) refuse both arms: the file is held to one grammar for either arm's copy. The capture arm's copy is neither made nor sealed here.
    pub(crate) fn sealed_by(inputs: &Inputs, seal: Seal<'_>) -> Result<Self, String> {
        let Some(targets) = &inputs.targets else {
            return Ok(Self {
                none: inputs.clone(),
                given: inputs.clone(),
                targets: None,
                kind: None,
                owed: None,
                capture_owed: std::cell::OnceCell::new(),
                _none: None,
            });
        };
        let failed = |error: std::io::Error| format!("the targets file: {:?}", error.kind());
        let bytes = targets_read(targets).map_err(failed)?;
        let copy = copy_of(&bytes, Copied::None)?;
        // The copy opens with the file's own kind, written as a JSON text behind the root's first key.
        let stated = copy.strip_prefix(br#"{"kind":"#.as_slice());
        let kind = stated.and_then(|rest| {
            let mut texts = serde_json::Deserializer::from_slice(rest).into_iter::<String>();
            texts.next()?.ok()
        });
        let kind = kind.ok_or_else(|| "the targets file: a copy that states no kind".to_owned())?;
        let owed = owed_of(&copy, Copied::None);
        let owed = owed.ok_or_else(|| "the targets file: a copy that states no ids".to_owned())?;
        let none = sealed(&copy, seal)?;
        Ok(Self {
            none: Inputs {
                targets: Some(none.path()),
                ..inputs.clone()
            },
            given: inputs.clone(),
            targets: Some(bytes),
            kind: Some(kind),
            owed: Some(owed),
            capture_owed: std::cell::OnceCell::new(),
            _none: Some(none),
        })
    }

    /// Holds the targets file to `kind`, the kind of the run's workload: a file whose root states another kind is refused, whatever rows it holds and with none. The judge reads a targets file against its workload's kind and refuses another, and each arm's copy carries the file's own kind, so without this hold such a file is refused only by the arm "none"'s judge, behind the retirement of an earlier run's files, the bind and both arms. A run calls it at its preflight, ahead of the gate and the bind. A run with no targets file passes.
    pub(crate) fn of_kind(self, kind: &str) -> Result<Self, String> {
        match &self.kind {
            Some(stated) if stated != kind => Err(format!(
                "the targets file: its kind {stated:?} is not the workload's kind {kind:?}"
            )),
            _ => Ok(self),
        }
    }

    /// The capture arm's inputs, with that arm's copy made of the targets file's bytes and sealed by `seal`: the run's inputs as they were given where the run has no targets file, and the refusal of a copy above the bound or of a failed seal ([`sealed`]) otherwise, which refuses the capture judge alone. Behind a seal this value holds the ids of the copy's rows, which [`owed`](Self::owed) states for the capture arm.
    pub(crate) fn capture_by(&self, seal: Seal<'_>) -> Result<CaptureInputs, String> {
        let Some(bytes) = &self.targets else {
            return Ok(CaptureInputs {
                inputs: self.given.clone(),
                _copy: None,
            });
        };
        let copy = copy_of(bytes, Copied::Capture)?;
        let owed = owed_of(&copy, Copied::Capture);
        let owed = owed.ok_or_else(|| "the targets file: a copy that states no ids".to_owned())?;
        let copy = sealed(&copy, seal)?;
        // A second seal of the same bytes states the same ids.
        let _ = self.capture_owed.set(owed);
        Ok(CaptureInputs {
            inputs: Inputs {
                targets: Some(copy.path()),
                ..self.given.clone()
            },
            _copy: Some(copy),
        })
    }

    /// The ids each arm owes a line of, for a run of the workload kind `kind`. With no targets file they are the ids of [`Owed::plain`]. With one they are the ids of the rows in each arm's sealed copy, as the file spells them: the arm "none"'s, whose copy this value was made with, and the capture arm's where [`capture_by`](Self::capture_by) sealed its copy, and `None` for that arm where it did not.
    pub(crate) fn owed(&self, kind: &str) -> Owed {
        match &self.owed {
            None => Owed::plain(kind),
            Some(none) => Owed {
                none: Some(none.clone()),
                capture: self.capture_owed.get().cloned(),
            },
        }
    }
}

/// Publishes `text` as the file `name` in the directory the owner lock `sealing` holds and returns its digest. A write that fails returns no digest and removes nothing at the name: the entry that stood there ahead of the write, another writer's file, or a file this write left there stays as it stands, and the next admitted run retires the name. At the staging name, `name` with the suffix `.tmp`, the cell's publication does remove: every write first unlinks an entry that stands there, and a write that fails ahead of its rename unlinks the staging file it made where that name still links it, while a staging entry that the writer reads as another file than the one it wrote stays. The writer reads the staging name and renames or unlinks it in a second call, so this holds among the cell's own commands, which publish under the owner lock: an entry that a writer outside that lock puts at the staging name between the two calls is renamed onto `name`, where the publication returns no digest, or is unlinked. A run judges no samples file without its digest.
pub(super) fn published_as(sealing: Option<&OwnerLock>, name: &str, text: &str) -> Option<String> {
    let held = binding::held_state(sealing?);
    let written = state::publish(&held, name, text.as_bytes());
    written.ok().map(|()| sha256_of(text.as_bytes()))
}

/// Seals a copy of `text` with `seal` and publishes `text` as the file `name` in the directory the owner lock `sealing` holds: the sealed copy, where the copy was sealed and the file published. A judge reads the copy and `RECORD` states the copy's own digest, so a judge's lines are of the bytes that digest names, whatever stands at the file's name by the judge's run; the file in the state directory is the published artifact. With no lock nothing is sealed, a seal that fails publishes nothing, and a publication that fails returns no copy, so a run judges no samples without their sealed copy.
pub(super) fn published_sealed(
    sealing: Option<&OwnerLock>,
    name: &str,
    text: &str,
    seal: Seal<'_>,
) -> Option<Pinned> {
    let sealing = sealing?;
    let copy = seal(text.as_bytes()).ok()?;
    let digest = published_as(Some(sealing), name, text)?;
    (digest == copy.sha256()).then_some(copy)
}

/// Publishes the capture tenure's samples file under the owner lock `sealing` and returns its sealed copy, by [`published_sealed`].
pub(super) fn published_capture(
    sealing: Option<&OwnerLock>,
    text: &str,
    seal: Seal<'_>,
) -> Option<Pinned> {
    published_sealed(sealing, CAPTURE_SAMPLES, text, seal)
}

/// Publishes a whole capture samples file and frees its text ahead of the capture samples' judge run, as the cell's `shed` frees the arm "none"'s. A run calls it behind the arm "none"'s verdict, so the text is held through that arm's judge run: the capture judge reads the sealed copy this returns, whose digest `RECORD` states, and what the run reads of `captured` behind this holds no text. A samples file with a phase open is not published and keeps its text.
pub(super) fn shed_capture(
    sealing: Option<&OwnerLock>,
    captured: &mut Captured,
    seal: Seal<'_>,
) -> Option<Pinned> {
    if !captured.samples.whole() {
        return None;
    }
    let copy = published_capture(sealing, captured.samples.text(), seal);
    captured.samples = Samples::bounded(0);
    copy
}

/// The entry at the capture samples' name in the held state directory `held`: `Ok` where a regular file stands there or nothing does, and the refusal of every other entry by the name.
fn capture_named(held: &Path) -> Result<bool, String> {
    match std::fs::symlink_metadata(held.join(CAPTURE_SAMPLES)) {
        Ok(entry) if entry.is_file() => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Ok(_) => Err(format!("{CAPTURE_SAMPLES}: no regular file")),
        Err(error) => Err(format!("{CAPTURE_SAMPLES}: {:?}", error.kind())),
    }
}

/// Removes the capture samples that an earlier run left in the held state directory `held`. An entry at the name that is no regular file is another writer's: it stays, and the run is refused there. The check and the removal each go by the name, so an entry that takes the name between the two is the one removed; the cell's seal of its record removes by name in the same way behind a publication that was replaced.
pub(super) fn stale(held: &Path) -> Result<(), String> {
    if !capture_named(held)? {
        return Ok(());
    }
    state::remove(held, CAPTURE_SAMPLES)
        .map_err(|error| format!("{CAPTURE_SAMPLES}: {:?}", error.kind()))
}

/// Retires what an earlier run left in the held state directory `held`, as the cell's `begun` does for its record and samples, with that run's capture samples beside them. The entry at the capture samples' name is held to a regular file or to nothing ahead of every removal, so a run refused for that entry has removed nothing. The cell's retirement runs next, and the capture samples go only behind it: a retirement that the cell refuses leaves the earlier run's capture samples with its record and samples. `left` is what the admission left unsynced of the identity record ([`Unsynced`]), and two of its states reach the retirement: `Nothing`, and `Own`, an identity left unsynced in a directory whose record is the run's own, which refuses the run behind the retirement as it does in `begun`. The third, `Elsewhere`, an identity left unsynced in a directory that states no record of the run, reaches no removal: that directory is not the run's to retire in, so every entry in `held` stays, the sweep reads as one that did not run, and the run is refused with the same `identity-unsynced` cut ahead of the admission's reason. `standing` is what the refusal leaves standing of the bind. Beside the run's refusal it returns whether the sweep itself ran whole: a run that the unsynced identity refuses behind a whole sweep has retired the earlier run's files all the same, and reads as one that did.
///
/// For `Elsewhere`, `retired_earlier` preserves the existing binding during hand-back.
///
/// For `Elsewhere`, [`retired_input`] returns `None`, so the `identity-unsynced` cut ends the run with exit 1.
pub(super) fn retired_earlier(
    held: &Path,
    boot: &str,
    left: Unsynced,
    standing: Standing,
) -> (bool, Result<(), (String, Standing)>) {
    let left = match left {
        Unsynced::Nothing => None,
        Unsynced::Own(left) => Some(left),
        Unsynced::Elsewhere(left) => {
            // `Standing::Published` preserves the existing binding during the hand-back because `Elsewhere` leaves the directory's ownership unverified.
            let standing = match standing {
                Standing::None | Standing::Stale | Standing::Unread => standing,
                _ => Standing::Published,
            };
            return (
                false,
                Err((format!("{IDENTITY_UNSYNCED}: {left}"), standing)),
            );
        }
    };
    let swept = capture_named(held)
        .and_then(|_| retired(held, boot))
        .and_then(|()| stale(held));
    let whole = swept.is_ok();
    let ended = match (left, swept) {
        (None, swept) => swept.map_err(|why| (why, standing)),
        (Some(left), Ok(())) => Err((format!("{IDENTITY_UNSYNCED}: {left}"), standing)),
        (Some(left), Err(why)) => Err((format!("{IDENTITY_UNSYNCED}: {left}; {why}"), standing)),
    };
    (whole, ended)
}

/// Whether `error` reads a missing entry: nothing at the name, or a level above it that is no directory.
fn missing(error: &std::io::Error) -> bool {
    use std::io::ErrorKind::{NotADirectory, NotFound};
    matches!(error.kind(), NotFound | NotADirectory)
}

/// `path` resolved at its deepest standing directory, with the rest of the path below it. `None` holds a path that no level of could be resolved for another reason than a missing entry: a check of such a path holds it as taken.
fn resolved(path: &Path) -> Option<PathBuf> {
    for above in path.ancestors() {
        let here = above.as_os_str().is_empty();
        match std::fs::canonicalize(if here { Path::new(".") } else { above }) {
            Ok(real) => return Some(real.join(path.strip_prefix(above).ok()?)),
            Err(error) if missing(&error) => {}
            Err(_) => return None,
        }
    }
    Some(path.to_owned())
}

/// Whether `own` holds for the entry of a level of `path`: each level as given, with its parent resolved ([`resolved`]) and no link followed at the level itself, and each level of the target of a link that the path leads through, to `links` links nested one in another. A path that leads through more links than that is held as one `own` holds for, and so is a level that cannot be read for another reason than a missing entry.
fn walked(path: &Path, links: usize, own: &dyn Fn(&Path) -> bool) -> bool {
    let levels: Vec<&Path> = path.ancestors().collect();
    levels.into_iter().rev().any(|level| {
        let (Some(parent), Some(name)) = (level.parent(), level.file_name()) else {
            return false;
        };
        let Some(parent) = resolved(parent) else {
            return true;
        };
        let entry = parent.join(name);
        let target = match std::fs::read_link(&entry) {
            Ok(target) => target,
            Err(error) if error.raw_os_error() == Some(libc::EINVAL) || missing(&error) => {
                return own(&entry);
            }
            Err(_) => return true,
        };
        let through = |fewer| walked(&parent.join(&target), fewer, own);
        own(&entry) || links.checked_sub(1).is_none_or(through)
    })
}

/// Whether the input at `path` stands at or below the name the run publishes the capture samples under in `state`, or that name with the suffix `.tmp`: by the entry of any level of the path as given, so a link at the name counts where it stands, by the entry of any level of a link's target that the path leads through, to forty links nested one in another, or by where the path leads through links ([`walked`]). Each path is resolved at its deepest standing directory, with the rest of the path below it. A path that leads through more links than that is held as reserved, and so is a path with a level that cannot be read for another reason than a missing entry: the check holds what it cannot read as taken. The cell's own check of the inputs reserves the names its run writes, and this name is none of them. The check compares paths and not directories, so an input that reaches the entry at the name by another spelling passes it: through a second mount of the state directory, by a name the directory folds onto this one, or as a hard link. A run compares each level of each input with the reserved entries by their numbers, inside its admission's probe and again ahead of the retirement ([`aliased_input`]).
pub(super) fn reserved(state: &Path, path: &Path) -> bool {
    let Some(state) = resolved(state) else {
        return true;
    };
    let own = |entry: &Path| {
        let first = (entry.strip_prefix(&state).ok()).and_then(|below| below.components().next());
        (first.and_then(|first| first.as_os_str().to_str()))
            .is_some_and(|name| name.strip_suffix(".tmp").unwrap_or(name) == CAPTURE_SAMPLES)
    };
    resolved(path).is_none_or(|path| own(&path)) || walked(path, 40, &own)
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

/// The six input paths of a run with their variables' names. The targets path is `targets`, the one its variable gives, since the checked inputs name the sealed copy in its place.
fn given<'i>(
    targets: Option<&'i PathBuf>,
    inputs: &'i Inputs,
) -> [(&'static str, Option<&'i PathBuf>); 6] {
    [
        ("KESTRIKE_CELL_WC_MANIFEST", Some(&inputs.wc_manifest)),
        ("KESTRIKE_CELL_WORKLOAD", Some(&inputs.workload)),
        ("KESTRIKE_CELL_TOOLS", Some(&inputs.tools)),
        ("KESTRIKE_CELL_TOP", Some(&inputs.top)),
        ("KESTRIKE_CELL_TARGETS", targets),
        ("KESTRIKE_CELL_SHAPE", inputs.shape.as_ref()),
    ]
}

/// The variable of the first input path that [`reserved`] holds of the run's state directory. The targets path is read from `var`, since the checked inputs name the sealed copy in its place.
pub(super) fn reserved_input(
    var: &dyn Fn(&str) -> Option<std::ffi::OsString>,
    inputs: &Inputs,
) -> Option<&'static str> {
    let targets = var("KESTRIKE_CELL_TARGETS").map(PathBuf::from);
    let held = |(name, path): &(&'static str, Option<&PathBuf>)| {
        path.is_some_and(|path| reserved(&inputs.state, path))
            .then_some(*name)
    };
    given(targets.as_ref(), inputs).iter().find_map(held)
}

/// The variable of the first input path that the cell's own check of an input holds of the run's state directory, as a name the cell's run writes there, or that this check cannot read: a lookup that fails holds its input as taken. The cell's check compares paths, so `inputs.state` is resolved first to the name its directory stands under now: given through the owner lock's descriptor, it is the directory the lock holds, whatever the state path leads to, and a state that cannot be resolved is refused by the state's own variable. The cell makes this check ahead of the admission, of the state path as it leads then; a run makes it again of the admitted directory ahead of the retirement of an earlier run's files, so that no input at one of those names in the admitted directory is retired as an earlier run's output. The targets path is read from `var`, as [`reserved_input`] reads it.
pub(super) fn colliding_input(
    var: &dyn Fn(&str) -> Option<std::ffi::OsString>,
    inputs: &Inputs,
) -> Option<&'static str> {
    let Ok(state) = std::fs::canonicalize(&inputs.state) else {
        return Some("KESTRIKE_CELL_STATE");
    };
    let targets = var("KESTRIKE_CELL_TARGETS").map(PathBuf::from);
    let taken = |(name, path): &(&'static str, Option<&PathBuf>)| {
        path.is_some_and(|path| collides(&state, path).unwrap_or(true))
            .then_some(*name)
    };
    given(targets.as_ref(), inputs).iter().find_map(taken)
}

/// The names of the entries that the cell's release unlinks inside a handoff directory an earlier run left, as the cell's binding lists them: the copy's mappings file, its staging entry and its lock file.
const HANDED: [&str; 3] = ["mappings", "mappings.tmp", "bind.lock"];

type Reserved = std::collections::HashSet<(u64, u64)>;

/// The device and inode numbers of each reserved entry: the entries of the state directory `held`, and beside them those of the device directory `device`, that a step of a measure run or of a characterization removes, renames over, truncates or clears. The numbers are a set, since a store can hold thousands of records and a caller compares each level of each input with them. In `held` each entry is read at its name with no link followed, each name also in its `.tmp` form: `record::RECORD` and `SAMPLES`, which the retirement removes and the publication renames over; `CAPTURE_SAMPLES`, the same for the capture arm; `record::IDENTITY`, whose `.tmp` entry is the claim mark that the admission unlinks; `crate::bind::MAPPINGS_NAME`, which the bind's record write renames over behind an unlink of its `.tmp` entry; `cell-unstopped`, which the cell removes where it holds another boot's id; `state::OWNER`, which the zeroing retires and the checkpoint renames over; `state::SCOPE`, which the checkpoint renames over; `binding::HANDOFF`, a directory that the release clears and removes, with the three entries of [`HANDED`] inside it, which the release unlinks when it clears a handoff directory that an earlier run left; and the soak store, `crate::soak::STORE_DIR`, with its `.kept` and `.removed` names, directories whose records the zeroing's cleanup of the store unlinks, and with its `.retiring` and `.keeping` names, the store's two markers, which the cell's publication renames over behind an unlink of the `.tmp` entry. The cell keeps the markers' names private, so they are spelled here. The store's names are read from the listing of `held` as well: the cell reserves every name whose part ahead of its first dot is the store's, so each such entry that stands is read, whatever follows the dot. The lookup by name finds an entry that a case-folding directory stores under another case of the name, which the listing's spelling leaves out. The cleanup unlinks each record by its name in the store, so every entry of the listing of the store and of its `.kept` and `.removed` directories is read as well, each through one descriptor of the directory opened with no link followed: an input that is a hard link of a record has that record's numbers. A name of the three that holds a file or a link has no entry to read. In `device`, which holds the authorization of each device's warm open and which the zeroing retires the run's own in, every entry of the listing is read, through one descriptor of the directory opened with no link followed; a device directory that does not stand has none. The cell reserves `cell-tape`, `cell-measures` and `bind.lock` by spelling, and no step removes or replaces an operator's file at them: the tool runner creates its staging file exclusively at `.cell-tape.<pid>.<clock>.out` or `.cell-measures.<pid>.<clock>.out` and writes neither name, and the owner lock opens `bind.lock` with no truncation and locks it, and in a candidate's executor its acquisition sets the mode of a lock file that stands to 0600, where the start form's acquisition sets no mode on a lock file that stands: a run compares its inputs with the entry at that name ahead of its first acquisition of the lock ([`locked_input`]), and its admission takes that lock through the guarded directory, in which the comparison was made ([`AdmittedDir::admitting`]), so the inventory does not hold it. A name with no entry gives no numbers; another error of a lookup or of a listing is returned.
fn reserved_numbers(held: &Path, device: &Path) -> std::io::Result<Reserved> {
    reserved_numbers_by(held, device, &|dir| std::fs::read_dir(dir))
}

/// Lookups by name can find reserved entries that `listing` omits.
pub(super) fn reserved_numbers_by(
    held: &Path,
    device: &Path,
    listing: &dyn Fn(&Path) -> std::io::Result<std::fs::ReadDir>,
) -> std::io::Result<Reserved> {
    use std::io::ErrorKind::{NotADirectory, NotFound};
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let numbers = |entry: &std::fs::Metadata| (entry.dev(), entry.ino());
    let mut named = Vec::new();
    let store = crate::soak::STORE_DIR;
    let (kept, removed) = (format!("{store}.kept"), format!("{store}.removed"));
    let (retiring, keeping) = (format!("{store}.retiring"), format!("{store}.keeping"));
    let compared = [
        record::RECORD,
        SAMPLES,
        CAPTURE_SAMPLES,
        record::IDENTITY,
        crate::bind::MAPPINGS_NAME,
        "cell-unstopped",
        state::OWNER,
        state::SCOPE,
        binding::HANDOFF,
        store,
        &kept,
        &removed,
        &retiring,
        &keeping,
    ];
    for name in compared {
        for entry in [held.join(name), held.join(format!("{name}.tmp"))] {
            match std::fs::symlink_metadata(entry) {
                Ok(entry) => named.push(numbers(&entry)),
                Err(error) if error.kind() == NotFound => {}
                Err(error) => return Err(error),
            }
        }
    }
    let handed = held.join(binding::HANDOFF);
    for name in HANDED {
        match std::fs::symlink_metadata(handed.join(name)) {
            Ok(entry) => named.push(numbers(&entry)),
            Err(error) if matches!(error.kind(), NotFound | NotADirectory) => {}
            Err(error) => return Err(error),
        }
    }
    // An entry that left its directory between the listing and its read has no numbers to compare.
    let mut listed = |dir: &Path, reserved: &dyn Fn(&std::ffi::OsStr) -> bool| {
        for entry in listing(dir)? {
            let entry = entry?;
            if !reserved(&entry.file_name()) {
                continue;
            }
            match entry.metadata() {
                Ok(entry) => named.push(numbers(&entry)),
                Err(error) if error.kind() == NotFound => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    };
    let stored = |name: &std::ffi::OsStr| {
        let first = name.to_str().and_then(|name| name.split('.').next());
        first == Some(store)
    };
    listed(held, &stored)?;
    let stores = [store, &kept, &removed].map(|name| (held.join(name), true));
    let mut through = Vec::new();
    for (dir, of_store) in stores.into_iter().chain([(device.to_owned(), false)]) {
        let opened = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(dir);
        let other = |error: &std::io::Error| {
            of_store && matches!(error.raw_os_error(), Some(libc::ENOTDIR | libc::ELOOP))
        };
        match opened {
            Ok(dir) => through.push(dir),
            Err(error) if error.kind() == NotFound || other(&error) => {}
            Err(error) => return Err(error),
        }
    }
    for dir in &through {
        let through = Path::new("/proc/thread-self/fd").join(dir.as_raw_fd().to_string());
        listed(&through, &|_| true)?;
    }
    Ok(named.into_iter().collect())
}

/// `aliased_input` returns the variable of the first input that is, or lies below, a reserved entry of the state directory `held` or of the cell's device directory, by device and inode ([`aliased_beside`]). The run makes this check under the owner lock inside [`probing`], before the admission removes the claim mark and ahead of the device's read, and again ahead of the retirement.
pub(super) fn aliased_input(
    var: &dyn Fn(&str) -> Option<std::ffi::OsString>,
    inputs: &Inputs,
    held: &Path,
) -> Option<&'static str> {
    let device = Path::new(super::super::cell::device::DEVICE_DIR);
    aliased_beside(var, inputs, held, device)
}

/// [`aliased_input`] with `device` as the cell's device directory: the variable of the first input whose path leads to or through a reserved entry ([`reserved_numbers`]), by the entry's device and inode. The numbers of each level of the input are compared ([`walked`]): the entry at each level of the path as given, each level of the target of a link the path leads through, and so each level of the path the input resolves to. Each level is also read as the caller gave it, by the kernel's own lookup, with links followed and with none followed at the level: that lookup reaches the entry the input's reader opens where a link's text leads elsewhere, as under a descriptor's link in `/proc` whose stated name is gone or holds another entry. So an input that is a reserved entry is refused, and so is an input below a reserved directory, whatever spelling leads there: a hard link, another mount of the state directory, a name the directory folds onto the reserved one and a link at a staging name all read the same numbers, where [`reserved_input`] and [`colliding_input`] compare spellings and pass them. A level beside a reserved entry has other numbers and refuses nothing. `aliased_beside` reads the targets path from `var`, skips missing levels, and returns the input's variable for another error of an input's lookup and the state's variable where a reserved entry cannot be read.
pub(super) fn aliased_beside(
    var: &dyn Fn(&str) -> Option<std::ffi::OsString>,
    inputs: &Inputs,
    held: &Path,
    device: &Path,
) -> Option<&'static str> {
    let Ok(named) = reserved_numbers(held, device) else {
        return Some("KESTRIKE_CELL_STATE");
    };
    aliased_among(var, inputs, &named)
}

/// The variable of the first input whose path leads to or through an entry of `named`, a set of device and inode numbers, by the comparison that [`aliased_beside`] states: each level of the path as given, read with links followed and with none followed at the level, the path resolved at its deepest standing directory, and each level of each link's target the path leads through ([`walked`]). A level that cannot be read for another reason than a missing entry counts as an entry of the set.
fn aliased_among(
    var: &dyn Fn(&str) -> Option<std::ffi::OsString>,
    inputs: &Inputs,
    named: &std::collections::HashSet<(u64, u64)>,
) -> Option<&'static str> {
    use std::os::unix::fs::MetadataExt;
    let numbered = |read: std::io::Result<std::fs::Metadata>| match read {
        Ok(found) => named.contains(&(found.dev(), found.ino())),
        Err(error) => !missing(&error),
    };
    let taken = |entry: &Path| numbered(std::fs::symlink_metadata(entry));
    // The empty ancestor of a relative path denotes the working directory.
    let given_as = |level: &Path| {
        let here = level.as_os_str().is_empty();
        let level = if here { Path::new(".") } else { level };
        numbered(std::fs::metadata(level)) || taken(level)
    };
    let targets = var("KESTRIKE_CELL_TARGETS").map(PathBuf::from);
    let aliased = |(name, path): &(&'static str, Option<&PathBuf>)| {
        let path = (*path)?;
        let through = path.ancestors().any(given_as)
            || resolved(path).is_none_or(|real| taken(&real))
            || walked(path, 40, &taken);
        through.then_some(*name)
    };
    given(targets.as_ref(), inputs).iter().find_map(aliased)
}

/// The name of the owner lock's file in a state directory. The binder's lock keeps its constant private, so it is spelled here.
const OWNER_LOCK: &str = "bind.lock";

/// The variable of the first input whose path leads to or through the entry at the owner lock's name in `held`, the held form of a run's guarded directory, by the entry's device and inode ([`aliased_among`]). A run makes this check under its guard and ahead of its first acquisition of the owner lock: in a candidate's executor the acquisition sets the mode of a lock file that stands to 0600, so an input that is a second name of that file, its numbers reached through another mount or a link, is refused here with its mode as it stood; the baseline's executor makes the same refusal, though the start form's acquisition sets no mode on a lock file that stands. The entry is read with no link followed. `None` where no entry stands at the name, since the acquisition then makes a file of its own, and the state's variable where the name cannot be read.
pub(super) fn locked_input(
    var: &dyn Fn(&str) -> Option<std::ffi::OsString>,
    inputs: &Inputs,
    held: &Path,
) -> Option<&'static str> {
    use std::os::unix::fs::MetadataExt;
    let mut named = std::collections::HashSet::new();
    for name in [OWNER_LOCK, GUARD] {
        match std::fs::symlink_metadata(held.join(name)) {
            Ok(entry) => named.insert((entry.dev(), entry.ino())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(_) => return Some("KESTRIKE_CELL_STATE"),
        };
    }
    if named.is_empty() {
        return None;
    }
    aliased_among(var, inputs, &named)
}

/// The refusal of a run whose identity record, read in the directory its owner lock holds, is not the run's own.
pub(crate) const IDENTITY_ELSEWHERE: &str = "KESTRIKE_CELL_STATE: the identity record in the directory the owner lock holds is not this run's";

/// The variable of the first input that the run's two checks hold of the directory the owner lock `lock` holds: the name the run reserves there ([`reserved_input`]) and the names the cell's run writes there ([`colliding_input`]), each with the state given through the lock's own descriptor, so the directory checked is the locked one, whatever the state path leads to.
pub(super) fn held_input(
    var: &dyn Fn(&str) -> Option<std::ffi::OsString>,
    inputs: &Inputs,
    lock: &OwnerLock,
) -> Option<&'static str> {
    let held = Inputs {
        state: binding::held_state(lock).join("."),
        ..inputs.clone()
    };
    reserved_input(var, &held).or_else(|| colliding_input(var, &held))
}

/// For `Unsynced::Nothing` and `Unsynced::Own`, `retired_input` protects retirement and staging in the locked directory by returning the variable for the first input that matches by path ([`held_input`]) or by device and inode ([`aliased_input`]), in that order. For `Unsynced::Elsewhere`, returning `None` preserves the admission's `identity-unsynced` cut. The checks inside the admission's probe ([`probing`]) cover every admission.
pub(super) fn retired_input(
    var: &dyn Fn(&str) -> Option<std::ffi::OsString>,
    inputs: &Inputs,
    lock: &OwnerLock,
    left: &Unsynced,
) -> Option<&'static str> {
    match left {
        Unsynced::Elsewhere(_) => None,
        Unsynced::Nothing | Unsynced::Own(_) => held_input(var, inputs, lock)
            .or_else(|| aliased_input(var, inputs, &binding::held_state(lock))),
    }
}

/// `probing` wraps `probe`, the read of a run's device, in the checks of the run's inputs against the locked directory: by path ([`held_input`]) and then by device and inode ([`aliased_input`]). The cell's admission runs its probe under the owner lock before it removes a stale claim mark or claims the identity, so both checks read the directory while a claim mark still stands, and an input they refuse ends the run with the device unread. Lock acquisition itself can create the lock file. `refused` keeps the input's variable because the cell's admission attributes a probe's failure to the device.
pub(super) fn probing<'p>(
    var: &'p dyn Fn(&str) -> Option<std::ffi::OsString>,
    inputs: &'p Inputs,
    refused: &'p std::cell::Cell<Option<&'static str>>,
    probe: impl FnOnce(&OwnerLock) -> Result<Device, String> + 'p,
) -> impl FnOnce(&OwnerLock) -> Result<Device, String> + 'p {
    move |lock| {
        let by_numbers = || aliased_input(var, inputs, &binding::held_state(lock));
        match held_input(var, inputs, lock).or_else(by_numbers) {
            Some(name) => {
                refused.set(Some(name));
                Err(name.to_owned())
            }
            None => probe(lock),
        }
    }
}

/// `unmarked` wraps `probe`, the cell's read of a run's device, in a read of the stop mark through the owner lock's descriptor, ahead of the device's discovery: where the locked directory holds a stop mark that the cell's `marked` refuses, a mark of this boot among them, the run is refused with the cell's words for it and `probe` is not called. The cell's read of the device reads the mark as well: this tree's cell through the lock's descriptor, and the start commit's cell at the path the lock resolved, which can lead to another directory than the locked one once that directory took the name behind the admission's last check of the path, so over that cell this read is the one that holds the mark to the locked directory. Over the start commit's cell the identity claim itself still goes by that name, so it can be made in the directory that took the name, and [`identified`] then refuses a run whose locked directory does not state it. `host` gives the boot's id; where it gives none, `unmarked` returns the cell's words for a host its probe cannot identify, `the host's identity`, and `probe` is not called: a second read of the host's identity inside `probe` can succeed, and the start commit's cell would then read the mark at the path the lock resolved alone.
pub(super) fn unmarked<'p>(
    host: &'p Host,
    probe: impl FnOnce(&OwnerLock) -> Result<Device, String> + 'p,
) -> impl FnOnce(&OwnerLock) -> Result<Device, String> + 'p {
    move |lock| {
        let (_, boot) = host.instance_and_boot().ok_or("the host's identity")?;
        marked(&binding::held_state(lock), &boot)?;
        probe(lock)
    }
}

/// Holds a run's admission to the directory its owner lock `lock` holds. The cell's admission reads, claims and syncs the identity record by a path of the state directory, and over the start commit's cell that path is the directory's name, which can lead to another directory than the lock's by then. The run retires an earlier run's files and publishes its own through the lock's descriptor. So the record is read again here through that descriptor, and the run is refused unless the record holds `line`, the run's identity line, byte for byte: no record, another run's, an entry that is no regular file and a record that cannot be read all refuse. The read changes nothing, so a claim that the admission wrote in another directory stays where it stands.
pub(super) fn identified(lock: &OwnerLock, line: &str) -> Result<(), String> {
    let held = binding::held_state(lock);
    match state::read_bounded(&held, record::IDENTITY, line.len()) {
        Ok(Some(stated)) if stated == line.as_bytes() => Ok(()),
        _ => Err(IDENTITY_ELSEWHERE.to_owned()),
    }
}

/// What an admission left unsynced of the identity record, read against the directory the admission's owner lock holds.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Unsynced {
    /// The admission left nothing unsynced, and the directory's identity record is the run's own.
    Nothing,
    /// The directory's identity record is the run's own, and the cell left its sync unproven: the text is the cell's reason.
    Own(String),
    /// The cell left the identity unsynced and the directory's identity record is not the run's own, as behind a claim that failed with an entry at the claim mark's name or that was rolled back: the text is the cell's reason, followed by the refusal of [`identified`].
    Elsewhere(String),
}

impl Unsynced {
    /// The run's identity claim under the admission's lock `lock`, which [`publishing_as`] holds the final lock to: the claim's two entries read through the lock's descriptor ([`Claim::under`]), or the refusal of a run whose claim cannot be read, by the state's variable. `Elsewhere` reads nothing and gives [`Claim::Elsewhere`], which stands under no lock, so the earlier run's record and samples stay even if the final lock reads this run's identity line.
    pub(super) fn claim(&self, lock: &OwnerLock) -> Result<Claim, String> {
        self.claim_by(lock, Claim::under)
    }

    /// [`claim`](Self::claim) with `read` as the read of the claim's two entries under `lock`. An error of `read` refuses the run with [`CLAIM_UNREAD`] and the error's kind.
    pub(super) fn claim_by(
        &self,
        lock: &OwnerLock,
        read: impl FnOnce(&OwnerLock) -> std::io::Result<Claim>,
    ) -> Result<Claim, String> {
        match self {
            Self::Nothing | Self::Own(_) => {
                read(lock).map_err(|error| format!("{CLAIM_UNREAD}: {:?}", error.kind()))
            }
            Self::Elsewhere(_) => Ok(Claim::Elsewhere),
        }
    }
}

/// The refusal of a run whose identity claim, the entries at the identity record's name and at the claim mark's name in the directory its owner lock holds, cannot be read under the admission's lock.
pub(crate) const CLAIM_UNREAD: &str =
    "KESTRIKE_CELL_STATE: the identity claim in the directory the owner lock holds was not read";

/// What [`admitted_held`] admitted: the cell's admission, its device and its owner lock, with what it left unsynced read against the directory that lock holds.
pub(super) struct Admission {
    pub(super) device: Device,
    pub(super) lock: OwnerLock,
    pub(super) left: Unsynced,
}

/// The cell's admission of a run with `probe` as the read of its device, held to the directory the admission's owner lock holds, with three outcomes. Where that directory's identity record is the run's own ([`identified`]), it returns what the cell admitted, with what the admission left unsynced. Where the record is not the run's and the admission left nothing unsynced, it returns the refusal [`IDENTITY_ELSEWHERE`], as it returns the cell's own refusal. Where the record is not the run's and the cell returned the identity as left unsynced, which it does with no record in place behind a claim that failed or was rolled back, it returns the admission as [`Unsynced::Elsewhere`], with the cell's reason ahead of that refusal: the driver cuts such a run as `identity-unsynced`, with exit 1 and a `RECORD`, where a refusal here would end it with exit 2 and drop the admission's reason. A run calls it ahead of the retirement of an earlier run's files, which acts through the lock's descriptor, so no file is retired in a directory whose record is not the run's: for the third outcome the retirement removes nothing ([`retired_earlier`]).
///
/// Admission reads the identity record once. For an unsynced admission, a read error or identity mismatch fixes the outcome as `Elsewhere` for the rest of the run. [`retired_earlier`] preserves the binding and [`Unsynced::claim`] gives [`Claim::Elsewhere`] even if a later read matches.
///
/// For `Elsewhere`, [`retired_input`] returns `None`, so the `identity-unsynced` cut ends the run with exit 1.
pub(super) fn admitted_held(
    base: &Base,
    owner: u32,
    probe: impl FnOnce(&OwnerLock) -> Result<Device, String>,
) -> Result<Admission, String> {
    admitted_held_by(base, owner, probe, identified)
}

/// Admission uses `read` once under the owner lock to verify the run's identity line. For an admission that left the identity unsynced, a read error selects `Elsewhere` even when the record contains that line; for one that left nothing unsynced, a read error refuses the run.
pub(super) fn admitted_held_by(
    base: &Base,
    owner: u32,
    probe: impl FnOnce(&OwnerLock) -> Result<Device, String>,
    read: impl FnOnce(&OwnerLock, &str) -> Result<(), String>,
) -> Result<Admission, String> {
    let Admitted { device, lock, left } = admit(base, owner, probe)?;
    let line = record::identity(base, &device.serial, &device.namespace);
    let left = match (read(&lock, &line), left) {
        (Ok(()), None) => Unsynced::Nothing,
        (Ok(()), Some(left)) => Unsynced::Own(left),
        (Err(elsewhere), Some(left)) => Unsynced::Elsewhere(format!("{left}; {elsewhere}")),
        (Err(elsewhere), None) => return Err(elsewhere),
    };
    Ok(Admission { device, lock, left })
}

/// The refusal of a run whose state directory an earlier run of this entry still holds by its guard.
pub(crate) const HELD_BY_A_RUN: &str =
    "KESTRIKE_CELL_STATE: another run of this entry holds the state directory";

/// A run reports `BUSY` when another command holds the state directory's lifecycle lock.
pub(crate) const BUSY: &str =
    "another start, fill, check, stop or measure of this state directory runs";

pub(crate) const GUARD: &str = "cell-run.lock";

/// `run_guard` returns `GUARD_FOREIGN` if the opened guard is nonregular or its link count differs from one.
pub(crate) const GUARD_FOREIGN: &str =
    "KESTRIKE_CELL_STATE: cell-run.lock is other than a regular file of one name";

/// `run_guard` returns `GUARD_RENAMED` if, under the lock, the guard's name identifies a different inode from the locked file or is free.
pub(crate) const GUARD_RENAMED: &str = "KESTRIKE_CELL_STATE: cell-run.lock was removed, moved or replaced while the run took its guard";

fn held_form(dir: &std::fs::File) -> PathBuf {
    use std::os::fd::AsRawFd;
    Path::new("/proc/thread-self/fd").join(dir.as_raw_fd().to_string())
}

/// `run_guard` opens [`GUARD`] under `held` with `O_NOFOLLOW`, requesting mode `0o600` on creation. It attempts an exclusive lock without waiting. The returned file holds the lock until drop.
///
/// # Errors
///
/// `run_guard` returns [`GUARD_FOREIGN`] if the opened guard is nonregular or its link count differs from one, [`HELD_BY_A_RUN`] on lock contention, and [`GUARD_RENAMED`] if the guard name is missing or identifies a different inode after locking. For other I/O errors, `run_guard` returns `KESTRIKE_CELL_STATE` with the guard name and error kind.
pub(super) fn run_guard(held: &Path) -> Result<std::fs::File, String> {
    run_guard_by(held, || ())
}

/// `run_guard_by` calls `opened` after validating the open file so tests can replace the directory entry before locking.
pub(super) fn run_guard_by(held: &Path, opened: impl FnOnce()) -> Result<std::fs::File, String> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let unread =
        |error: std::io::Error| format!("KESTRIKE_CELL_STATE: {GUARD}: {:?}", error.kind());
    let entry = held.join(GUARD);
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&entry)
        .map_err(unread)?;
    let own = file.metadata().map_err(unread)?;
    if !own.is_file() || own.nlink() != 1 {
        return Err(GUARD_FOREIGN.to_owned());
    }
    opened();
    match file.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => return Err(HELD_BY_A_RUN.to_owned()),
        Err(std::fs::TryLockError::Error(error)) => return Err(unread(error)),
    }
    // A lock on a file that left the guard's name excludes only runs that already opened that file, so the name must still identify the locked inode.
    match std::fs::symlink_metadata(&entry) {
        Ok(named) if (named.dev(), named.ino()) == (own.dev(), own.ino()) => Ok(file),
        Ok(_) => Err(GUARD_RENAMED.to_owned()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Err(GUARD_RENAMED.to_owned()),
        Err(error) => Err(unread(error)),
    }
}

/// The directory a run was admitted in, held open from ahead of its admission to its end. While it lives, the directory's device and inode numbers cannot pass to another directory, so the numbers it reads hold the locks the run compares with them to that directory: the admission's lock, the tenure's lock and the sealing lock taken again behind a tenure, a directory removed and made again at the name among the others. The bind takes the binder's lock by the path the admission's lock resolved, which the cell's bind checks under that lock, and is not compared. The release and the hand-back of an unfinished bind go by that path as well, and are started only where it still leads to this directory ([`released_in`]). It also holds the run's guard, an exclusive lock on a file of the run's own in that directory, [`GUARD`], made and opened through the directory's descriptor ([`run_guard`]); runs of this entry alone lock that file. A run takes the guard ahead of its admission, so a second run of this entry in that directory is refused while the first lives with no owner lock taken by it: the first run's own attempts at the owner lock never find it held by a run the guard refuses, and no run of this entry seals over the files of another run of this entry admitted behind it. The guard excludes runs of this entry alone: the cell's own measure and its other commands take the owner lock by the state directory's name and never the guard, so one of them that runs where this run holds no owner lock writes the names this run seals. A guard file that is removed, moved aside or replaced while its run lives stops excluding later runs: the next run of this entry locks the file it finds or makes at the name, and it then stands to the first run as a command of the cell does. A run that retired those names at its admission then publishes nothing under the lock it ends with ([`publishing`]), and the seal behind a lock taken again is refused for a mappings record as well ([`resealed`]). Every run pins the entries at those names under its admission's lock, also where its retirement failed or was refused, and seals only where each still stands as pinned ([`Outputs`]). Beside the guard this value holds the cell's lifecycle lock, taken through the open directory ahead of the admission ([`alone`](Self::alone)): a start, fill, check or measure of the cell in this directory ends as busy, and a stop waits for the lock up to its own limit, until the run frees the lock behind its release or its hand-back ([`cycle_freed`](Self::cycle_freed)), so the binding a run can still release is adopted by no such command.
pub(crate) struct AdmittedDir {
    dir: std::fs::File,
    cycle: std::cell::Cell<Option<std::fs::File>>,
    _guard: std::fs::File,
}

impl AdmittedDir {
    /// `at` opens `state` with `O_DIRECTORY` and `O_NOFOLLOW` and takes the run's guard in the opened directory ([`run_guard`]). [`admitting`](Self::admitting) holds the admission's lock to that directory.
    pub(crate) fn at(state: &Path) -> Result<Self, String> {
        Self::guarding(Self::opened(state)?)
    }

    pub(super) fn ruled_at(state: &Path, owner: u32, device: &Path) -> Result<Self, String> {
        let dir = Self::opened(state)?;
        let held = held_form(&dir);
        state_rule(&held.join("."), owner).map_err(|why| format!("KESTRIKE_CELL_STATE: {why}"))?;
        held_apart(&held, device)?;
        Self::guarding(dir)
    }

    fn opened(state: &Path) -> Result<std::fs::File, String> {
        use std::os::unix::fs::OpenOptionsExt;
        let unread = |error: std::io::Error| format!("KESTRIKE_CELL_STATE: {:?}", error.kind());
        let opened = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(state);
        opened.map_err(unread)
    }

    fn guarding(dir: std::fs::File) -> Result<Self, String> {
        let guard = run_guard(&held_form(&dir))?;
        Ok(Self {
            dir,
            cycle: std::cell::Cell::new(None),
            _guard: guard,
        })
    }

    /// The device and inode numbers of the directory, read from the open descriptor. They name the admitted directory and no other for as long as this value lives.
    pub(crate) fn identity(&self) -> Option<(u64, u64)> {
        use std::os::unix::fs::MetadataExt;
        let held = self.dir.metadata().ok()?;
        Some((held.dev(), held.ino()))
    }

    /// The held form of the directory: the path of this value's open descriptor under `/proc/thread-self/fd`. It leads to the admitted directory, whatever stands at the directory's name, while this value lives and on a thread that holds the descriptor at its number.
    pub(crate) fn held(&self) -> PathBuf {
        held_form(&self.dir)
    }

    /// The open descriptor of the directory, lent for a read of the directory's numbers from the descriptor itself: `stand::tenured` takes it so and holds the tenure's lock to those numbers, with the borrow keeping the descriptor open through its comparisons. A borrower uses the descriptor only to read the directory's numbers.
    fn descriptor(&self) -> &std::fs::File {
        &self.dir
    }

    /// `alone` acquires the cell's lifecycle lock before the admission's owner lock and holds the lifecycle lock until [`cycle_freed`](Self::cycle_freed). If another command holds the lifecycle lock, `alone` returns [`BUSY`] as an error.
    pub(super) fn alone(self) -> Result<Self, String> {
        use super::super::cell::commands::lifecycle;
        use std::io::ErrorKind::WouldBlock;
        let stated = |why: String| format!("KESTRIKE_CELL_STATE: {why}");
        let cycle = lifecycle(&self.held()).map_err(|error| match error.kind() {
            WouldBlock => stated(BUSY.to_owned()),
            kind => stated(format!("the lifecycle lock: {kind:?}")),
        })?;
        self.cycle.set(Some(cycle));
        Ok(self)
    }

    /// `cycle_freed` releases the lifecycle lock that [`alone`](Self::alone) took; the run's guard stays held. A run calls it once its release or its hand-back has returned.
    pub(super) fn cycle_freed(&self) {
        drop(self.cycle.take());
    }

    /// The cell's admission under this guard, taken through the guarded directory and held to it: the admission is handed the state as the guard's held form ([`held`](Self::held)), so the cell's rule of a state directory and its acquisition of the owner lock act in the directory the guard holds, whatever stands at the state path's name by then, and over this tree's cell its claim of the identity does as well, through the lock's held form. Over the start commit's cell the claim of the identity goes by the path the lock resolved, as the doc of [`unmarked`] says: a directory that takes that path behind the probe's comparisons can receive the identity record, and [`identified`] then refuses a run whose locked directory does not state it. The owner lock's file is made, and in a candidate's executor its mode set, in the guarded directory alone: the entry that [`locked_input`] compared the inputs with, and no `bind.lock` of another directory. The run is refused with [`GUARDED_ELSEWHERE`] unless the admission's lock holds the directory the guard was taken on, by that directory's numbers ([`admitted_held`]), and unless the state path of `base`, the operator's, read with no link followed at its name, names that directory by the same numbers: a path that leads to another directory or to none, or that cannot be read, refuses the run. Both are compared inside the admission's probe, ahead of `probe` itself: the cell's admission runs its probe under the owner lock and ahead of every change it makes in the directory beyond the lock's own file, so behind a state path that was led elsewhere the device is not read, no input is checked and no identity is claimed, and the directory the path leads to is not opened, so it gains no entry and none of its entries changes. The refused entrant has held the guarded directory's owner lock, and no other directory's, for the time of its admission. Both are compared once more behind the admission, so an admission that returned without a call of its probe is refused as well. What stands at `bind.lock` in the guarded directory can still be replaced between the input check and the acquisition by another writer of that directory, which the guard does not hold out.
    pub(super) fn admitting(
        self,
        base: &Base,
        owner: u32,
        probe: impl FnOnce(&OwnerLock) -> Result<Device, String>,
    ) -> Result<(Self, Admission), String> {
        use std::os::unix::fs::MetadataExt;
        // The guard's numbers are read once: an unread guard and an unread lock each refuse, and two reads that both fail do not compare equal.
        let guarded = self.identity();
        // The operator's path is read at its name with no link followed, and a name that cannot be read names no directory.
        let named = || {
            let named = std::fs::symlink_metadata(&base.state).ok();
            named.map(|named| (named.dev(), named.ino()))
        };
        let here =
            |lock: &OwnerLock| guarded.is_some() && identity(lock) == guarded && named() == guarded;
        // The cell's admission words a probe's refusal as the device's, so the refusal of a lock on another directory is kept here and not read from the admission's words.
        let elsewhere = std::cell::Cell::new(false);
        let held = |lock: &OwnerLock| match here(lock) {
            true => probe(lock),
            false => {
                elsewhere.set(true);
                Err(GUARDED_ELSEWHERE.to_owned())
            }
        };
        // The admission acts through the guard's descriptor: its lock file is the guarded directory's, whatever the state path's name leads to.
        let through = Base {
            state: self.held().join("."),
            ..base.clone()
        };
        let admitted = admitted_held(&through, owner, held);
        if elsewhere.get() {
            return Err(GUARDED_ELSEWHERE.to_owned());
        }
        let admitted = admitted?;
        match here(&admitted.lock) {
            true => Ok((self, admitted)),
            false => Err(GUARDED_ELSEWHERE.to_owned()),
        }
    }
}

/// The refusal of a run whose admission's owner lock holds another directory than the one its guard was taken on, or whose state path names another directory than that one, or none, under that lock.
pub(crate) const GUARDED_ELSEWHERE: &str =
    "KESTRIKE_CELL_STATE: the owner lock holds another directory than the run's guard";

/// A run's entry into its state directory: the cell's rule of a state directory on the directory at the state path of `base`, then the run's guard in that directory ([`AdmittedDir::ruled_at`]), then the cell's lifecycle lock through the guarded directory ([`AdmittedDir::alone`]), and then the cell's admission under both ([`AdmittedDir::admitting`]). The rule, mode 0700 and `owner` as the directory's owner, is read through the opened directory's descriptor ahead of the guard and of the lifecycle lock, which each make a lock file: a directory that the rule refuses is refused by the state's variable with no lock taken and no lock file made in it, and the cell's admission reads the rule again through the guard's held form, ahead of its owner lock. A run the guard refuses takes no owner lock, probes no device and writes nothing, so it leaves each attempt of the run that holds the guard at the owner lock as it would be with no second run. A run that finds the lifecycle lock held ends with [`BUSY`], with no owner lock taken and no device probed. A run whose state path was led to another directory between its guard and its admission is refused by the comparison inside its probe, with no lock taken in that other directory and no entry of it made or changed: the admission takes its owner lock through the guarded directory ([`AdmittedDir::admitting`]).
///
/// After checking mode and owner, `entered` repeats the input check's overlap check through the opened directory's descriptor ([`held_apart`]). If the state path changed after the input check and the opened directory overlaps the cell's device directory, `entered` returns the state variable's name before the guard and the lifecycle lock create their lock files. A run with its inputs enters by [`entered_with`], which also compares them with the owner lock's file ahead of every lock; `entered` itself compares none.
pub(super) fn entered(
    base: &Base,
    owner: u32,
    probe: impl FnOnce(&OwnerLock) -> Result<Device, String>,
) -> Result<(AdmittedDir, Admission), String> {
    let device = Path::new(super::super::cell::device::DEVICE_DIR);
    entered_beside(base, owner, device, |_| None, probe)
}

/// [`entered`] for a run with its inputs: ahead of the lifecycle lock and of every acquisition of the owner lock, the inputs are compared, through the guard's descriptor, with the entry at the owner lock's name in the guarded directory ([`locked_input`]), and an input that leads to that entry refuses the run by its variable, with no lock taken and no lock file's mode changed.
pub(super) fn entered_with(
    var: &dyn Fn(&str) -> Option<std::ffi::OsString>,
    inputs: &Inputs,
    owner: u32,
    probe: impl FnOnce(&OwnerLock) -> Result<Device, String>,
) -> Result<(AdmittedDir, Admission), String> {
    let device = Path::new(super::super::cell::device::DEVICE_DIR);
    let unlocked = |held: &Path| locked_input(var, inputs, held);
    entered_beside(&inputs.base(), owner, device, unlocked, probe)
}

/// [`entered`] with `device` as the cell's device directory and `unlocked` as the check a run makes of the guarded directory, by its held form, ahead of every lock: behind the state rule and the overlap check ([`held_apart`]) and ahead of the lifecycle lock, the variable that `unlocked` returns refuses the run. A case hands in a device directory of its own and a check of its own.
pub(super) fn entered_beside(
    base: &Base,
    owner: u32,
    device: &Path,
    unlocked: impl FnOnce(&Path) -> Option<&'static str>,
    probe: impl FnOnce(&OwnerLock) -> Result<Device, String>,
) -> Result<(AdmittedDir, Admission), String> {
    let guard = AdmittedDir::ruled_at(&base.state, owner, device)?;
    if let Some(name) = unlocked(&guard.held()) {
        return Err(name.to_owned());
    }
    guard.alone()?.admitting(base, owner, probe)
}

pub(super) fn held_apart(held: &Path, device: &Path) -> Result<(), String> {
    use super::super::cell::owner::{Overlap, overlap};
    match overlap(&held.join("."), device) {
        Overlap::Apart => Ok(()),
        Overlap::DeviceUnread(kind) => Err(format!(
            "KESTRIKE_CELL_STATE: device-directory view {kind:?}"
        )),
        Overlap::Overlapping | Overlap::StateUnread(_) => Err("KESTRIKE_CELL_STATE".to_owned()),
    }
}

/// The owner lock of the directory the run was admitted in, taken again behind a tenure that released its own. The lock is taken through the admitted directory's own descriptor, by the held form of `admitted` ([`AdmittedDir::held`]), and not by the state directory's name: the lock file is made and the lock taken in the admitted directory, whatever stands at the name, so no other directory has a lock taken or a lock file made in it. The run seals nothing in each of three outcomes, which the code meets in this order: where the numbers of `admitted` cannot be read, no lock is asked for and none is taken; where the acquisition then fails, the run holds no lock, as with a lock that another descriptor holds (`WouldBlock`) and with an admitted directory that was removed, in which no lock file can be made (`NotFound`); and only behind a lock taken is the name `state` read, with no link followed at the name, and held to the admitted directory by its numbers before the lock is returned, as is the lock's own directory, and there the lock is released where the name leads to another directory or to none, or the lock's own directory reads other numbers.
///
/// The run's guard excludes runs of this entry alone, so a run of the cell's own measure, or another of its commands, can write in the admitted directory while this run holds no owner lock. `retired` says that this run retired an earlier run's record, samples and capture samples at its admission. It has published under none of those names since, so under the lock taken again an entry at one of them was published by another, and a mappings record is another's bind or one that this run's own release, or an earlier run's, left standing: the lock is then released and the run seals nothing, with each entry left as it stands ([`unwritten`]). A mappings record that this run's own release left cannot be told from another's, so such a run seals nothing either. A run whose retirement failed or was refused left some of those names as the earlier run's, and its seal is held to those entries in place of their absence. `outputs` is the snapshot of the three names that the run took under its admission's lock behind the retirement attempt ([`Outputs`]), and every run's seal is held to it: where a name holds another entry than the pinned one, or an entry where the snapshot read none, the lock is released and each entry stays as it stands. A snapshot that was not read releases the lock as well.
pub(crate) fn resealed(
    state: &Path,
    admitted: &AdmittedDir,
    (retired, outputs): (bool, Option<&Outputs>),
) -> Option<OwnerLock> {
    resealed_by(state, admitted, (retired, outputs), OwnerLock::acquire)
}

/// [`resealed`] with `acquire` as the acquisition of the owner lock at the path it is handed, which is the held form of `admitted`: a case changes inside it what stands at the state directory's name.
pub(super) fn resealed_by(
    state: &Path,
    admitted: &AdmittedDir,
    (retired, outputs): (bool, Option<&Outputs>),
    acquire: impl FnOnce(&Path) -> std::io::Result<OwnerLock>,
) -> Option<OwnerLock> {
    use std::os::unix::fs::MetadataExt;
    let numbers = admitted.identity()?;
    let lock = acquire(&admitted.held()).ok()?;
    let named = std::fs::symlink_metadata(state).ok()?;
    let here = (named.dev(), named.ino()) == numbers && identity(&lock) == Some(numbers);
    let unchanged = outputs.is_some_and(|outputs| outputs.stands(&lock));
    (here && unchanged && (!retired || unwritten(&lock))).then_some(lock)
}

/// Whether the directory the owner lock `lock` holds has no entry at a name a run of this entry or of the cell's own measure publishes under behind its admission: the record's, the samples' and the capture samples'. An entry of any kind at one of them counts, with no link followed, and so does a name that cannot be read.
pub(super) fn unpublished(lock: &OwnerLock) -> bool {
    let held = binding::held_state(lock);
    [record::RECORD, SAMPLES, CAPTURE_SAMPLES]
        .into_iter()
        .all(|name| absent(held.join(name)))
}

/// Whether nothing stands at `entry`, read with no link followed; a name that cannot be read counts as standing.
fn absent(entry: PathBuf) -> bool {
    let read = std::fs::symlink_metadata(entry);
    matches!(read, Err(error) if error.kind() == std::io::ErrorKind::NotFound)
}

/// Whether the directory the owner lock `lock` holds has no entry at a name a run publishes under ([`unpublished`]) and no mappings record.
pub(super) fn unwritten(lock: &OwnerLock) -> bool {
    unpublished(lock) && absent(binding::mappings_path(&binding::held_state(lock)))
}

/// The lock a run publishes its samples and seals its record under, of `held`, the lock it ends with: that lock, where the run may publish under it. A run that retired an earlier run's files at its admission (`retired`) has published under none of their names, and each lock it ends with was taken again behind an earlier one's release: the tenure's lock, which stays in custody behind an unproven stop, by the state directory's name behind the bind's, and the lock of [`resealed`] through the admitted directory's descriptor behind the tenure's. So where an entry stands at one of those names, another run published it in between, and this run publishes nothing: `None`, with each entry left as it stands. The lock itself stays with the run to its end. A mappings record is not read here: under a lock in custody it is the run's own bind.
pub(super) fn publishing(held: Option<&OwnerLock>, retired: bool) -> Option<&OwnerLock> {
    held.filter(|lock| !retired || unpublished(lock))
}

/// The identity claim of the directory an owner lock holds, as two entries read with no link followed: the one at the identity record's name and the one at the name of the cell's claim mark, each nothing or the entry there, which this value keeps open so that its device and inode numbers pass to no other entry while it lives. This tree's cell links the file of its identity claim at the mark's name ahead of the identity record's own link and removes the mark behind the claim's verdict. It keeps the mark where that verdict leaves the claim's end unproven or unresolved, and where the mark's own removal is unproven. Its next admission removes a mark it finds only where the mark is a regular file with one link and the directory's identity record is the admitted run's own line, or is absent with no bound volume on record: such a mark is a cut claim's. Every other mark stays. A mark with another link count leaves the admission's identity unsynced where it holds the run's line and refuses the run where it holds another; a mark that is no regular file or cannot be read leaves the identity unsynced; and under an identity record of another run, or a bound volume with no identity record, the admission is refused with the mark untouched. The start commit's cell writes no mark. So under a run's locks the record is the entry the run's admission claimed or found, and the mark is absent or is the entry that admission left: a record that is another entry, and a mark that appears, goes or changes, between two of the run's locks is another command's claim, also where that claim's record reads the run's own line and its mark is gone again. The mark's name is the identity record's with the staging suffix; the cell keeps its constant private, so it is spelled here. A run carries one from behind its admission to its end: a claim that cannot be read refuses the run ahead of the retirement and the bind ([`Unsynced::claim`]).
pub(super) enum Claim {
    /// The two entries as they were read under a lock, each nothing or the entry kept open.
    Pinned {
        record: Option<std::fs::File>,
        mark: Option<std::fs::File>,
    },
    /// The claim of a run whose admission left the identity unsynced in a directory that states no record of the run ([`Unsynced::Elsewhere`]): nothing is read for it, and it stands under no lock.
    Elsewhere,
}

impl Claim {
    /// Reads the claim in the directory `lock` holds, through the lock's descriptor ([`read`](Self::read)).
    pub(super) fn under(lock: &OwnerLock) -> std::io::Result<Self> {
        Self::read(&binding::held_state(lock))
    }

    /// Reads the claim's two entries in the directory `held`. A name with no entry reads as nothing there; every other error of an open is returned, since a claim that was not read cannot be held to a later one.
    pub(super) fn read(held: &Path) -> std::io::Result<Self> {
        Ok(Self::Pinned {
            record: entry_at(held, record::IDENTITY)?,
            mark: entry_at(held, &format!("{}.tmp", record::IDENTITY))?,
        })
    }

    /// Whether the claim in the directory `lock` holds is as this value read it: at each of the two names still nothing, or still the entry this value keeps open, by its device and inode numbers. A claim that cannot be read now does not stand, and [`Elsewhere`](Self::Elsewhere) stands under no lock.
    pub(super) fn stands(&self, lock: &OwnerLock) -> bool {
        let (Self::Pinned { record, mark }, Ok(Self::Pinned { record: r, mark: m })) =
            (self, Self::under(lock))
        else {
            return false;
        };
        same_entry(record, &r) && same_entry(mark, &m)
    }
}

/// `Ok(Some(file))` pins the device and inode of `held/name` itself, including a final symlink, even after unlinking. `Ok(None)` denotes `NotFound`; every other open error is returned.
fn entry_at(held: &Path, name: &str) -> std::io::Result<Option<std::fs::File>> {
    use std::os::unix::fs::OpenOptionsExt;
    let opened = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_NOFOLLOW)
        .open(held.join(name));
    match opened {
        Ok(entry) => Ok(Some(entry)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn same_entry(then: &Option<std::fs::File>, now: &Option<std::fs::File>) -> bool {
    use std::os::unix::fs::MetadataExt;
    let numbers = |entry: &std::fs::File| {
        let read = entry.metadata().ok();
        read.map(|entry| (entry.dev(), entry.ino()))
    };
    match (then, now) {
        (None, None) => true,
        (Some(then), Some(now)) => {
            let then = numbers(then);
            then.is_some() && then == numbers(now)
        }
        _ => false,
    }
}

/// `Outputs` pins each present output entry by device and inode, including a final symlink. The run takes the snapshot under its admission lock after the retirement attempt, so each name the sweep unlinked appears absent even if the sweep later failed. `stands` succeeds only when each absent name remains absent and each present name still identifies its pinned entry. In-place writes preserve entry identity and pass the check.
pub(crate) struct Outputs([Option<std::fs::File>; 3]);

impl Outputs {
    const NAMES: [&'static str; 3] = [record::RECORD, SAMPLES, CAPTURE_SAMPLES];

    /// The pin of the three names in the directory `lock` holds, read through the lock's descriptor ([`read`](Self::read)).
    pub(super) fn under(lock: &OwnerLock) -> std::io::Result<Self> {
        Self::read(&binding::held_state(lock))
    }

    /// `read` pins missing entries as absent and returns the first other open error in `Self::NAMES` order. On error, [`pin_read`] stops the run before binding.
    pub(super) fn read(held: &Path) -> std::io::Result<Self> {
        let [record, samples, capture] = Self::NAMES.map(|name| entry_at(held, name));
        Ok(Self([record?, samples?, capture?]))
    }

    pub(super) fn stands(&self, lock: &OwnerLock) -> bool {
        let same = |now: Self| (self.0.iter().zip(&now.0)).all(|(then, now)| same_entry(then, now));
        Self::under(lock).is_ok_and(same)
    }
}

/// When reading the output pin under the admission lock fails, [`pin_read`] reports `OUTPUTS_UNREAD` followed by the I/O error kind.
pub(crate) const OUTPUTS_UNREAD: &str =
    "KESTRIKE_CELL_STATE: the entries at the run's output names were not read";

/// After the retirement attempt, [`Outputs::under`] reads the three output names under the admission lock. A successful read lets the run continue even when all three names are empty. A read error cuts the run before the limit check and bind. `pin_read` returns the cut, [`OUTPUTS_UNREAD`] followed by the I/O error kind, with the standing for `step`. The run records the cut in its `RECORD` and exits with status 1.
pub(super) fn pin_read(
    outputs: Result<&Outputs, &std::io::Error>,
    step: Binding,
) -> Result<(), (String, Standing)> {
    match outputs {
        Ok(_) => Ok(()),
        Err(unread) => {
            let cut = format!("{OUTPUTS_UNREAD}: {:?}", unread.kind());
            Err((cut, standing_of(step)))
        }
    }
}

/// `untouched` returns `held` only when `outputs` was read and [`Outputs::stands`] holds under that lock. A changed entry or an unread snapshot yields `None`.
pub(super) fn untouched<'l>(
    held: Option<&'l OwnerLock>,
    outputs: Option<&Outputs>,
) -> Option<&'l OwnerLock> {
    held.filter(|lock| outputs.is_some_and(|outputs| outputs.stands(lock)))
}

/// The lock of [`publishing`] where the directory it holds still states this run: `line` is the run's identity line, which the admission held that directory to ([`identified`]), but for an admission that left the identity unsynced in a directory that states no record of the run ([`Unsynced::Elsewhere`]): that directory does not state the run, and the run is given no lock here. Each lock a run ends with was taken again behind an earlier one's release, and the run's guard excludes runs of this entry alone, so a command of the cell could have cleared the directory and claimed it for another run in between, with the directory's numbers and the absence of the retired names as they were. The identity record is therefore read once more through the final lock, and a directory that states another run, or none, gives the run no lock to publish under: it seals nothing there. The claim's two entries are held with the record's bytes: `claim` is what stood at the identity record's name and at the claim mark's name under the admission's lock ([`Claim`]), and the run publishes only where the same stands at each under the final lock, the same entry or still nothing. So a command that claimed the identity again in between gives the run no lock, also where its record reads this run's own line: that record is another entry than the one the admission pinned, whether the command's mark still stands or is gone again, and a mark that the admission left and that went shows the same. A claim that cannot be read now gives the run no lock either, and neither does the claim of an admission that left the identity unsynced in a directory that states no record of the run ([`Claim::Elsewhere`]); a claim that could not be read at the admission refused the run there ([`Unsynced::claim`]). A writer that changes the pinned record's bytes in place and puts them back ahead of the final read is not seen.
pub(super) fn publishing_as<'l>(
    held: Option<&'l OwnerLock>,
    retired: bool,
    line: &str,
    claim: &Claim,
) -> Option<&'l OwnerLock> {
    publishing(held, retired)
        .filter(|lock| identified(lock, line).is_ok())
        .filter(|lock| claim.stands(lock))
}

/// The refusal of a release or a hand-back where the entry at the binder's state path is not read as the directory the run was admitted in: another entry stands there, nothing does, or the admitted directory's numbers were not read.
pub(crate) const RELEASED_ELSEWHERE: &str = "the state directory's path is not read as the directory the run was admitted in: nothing was released through it, and the binding stands for stop";

/// The cell's release of the device of `serial`, started only where the binder's state path still leads to the directory the run was admitted in. The binder takes its lock, reads its record and restores the device through that path, the one the admission's owner lock resolved ([`steps_behind`]), so a release behind a path that leads elsewhere would consult and change another directory. `admitted` lends the admitted directory itself, held open: the call reads that directory's numbers from its descriptor inside the call, as `stand::tenured` reads them from the descriptor it is lent, so the borrow keeps the directory open through the comparison and no caller can hand the call numbers of a directory it has dropped, which another directory could have taken since. The entry at the path is read directly ahead of the release, with no link followed, against those numbers: where it is another entry, or the numbers cannot be read, nothing is released and nothing at the path is touched. The name can still change between this read and the binder's own open of the path. The bind and the tenure's bind go by the same path: the cell's bind checks it under the admission's lock ahead of the binder's work, and the tenure is refused behind its bind where its lock holds another directory. Where the cell's release answers that the state directory's owner lock is held ([`RELEASE_BUSY`]), the release is asked again, behind a wait of [`RELEASE_PAUSE`] and a new read of the path, to [`RELEASE_ASKS`] asks in all and only inside `limit_us`, the release's own limit, which the clock is read against before each wait and again after it: a command that takes this directory's owner lock by the state directory's name holds it for a time, and one ask that met it would leave the device bound. A run of this entry takes its admission's lock through its own guarded directory and holds no lock of another ([`AdmittedDir::admitting`]). The binder asks for the lock ahead of every read and change of its own, so an ask it refuses so read no record and changed no binding. In a candidate's executor the lock's acquisition sets the mode of the lock's file, `bind.lock`, to 0600 on the descriptor it opened, where that file is a regular file of the expected owner with one link and states another mode, ahead of its attempt at the lock, so a refused ask can leave that mode changed. In the baseline's executor, over the start form of the cell, the acquisition sets no mode on a lock file that stands, so a refused ask leaves its mode as it stood. A holder that keeps the lock past the asks leaves the cell's answer as it is.
pub(super) fn released_in(
    serial: &str,
    whole: Option<&Recorded>,
    held: (&dyn Steps, &AdmittedDir),
    limit_us: u64,
) -> Released {
    let pause = || std::thread::sleep(RELEASE_PAUSE);
    released_in_by(serial, whole, held, limit_us, clock_us, pause)
}

/// The most asks of the cell's release that [`released_in`] makes of one release while each answer is [`RELEASE_BUSY`].
pub(super) const RELEASE_ASKS: u32 = 50;

/// The wait of [`released_in`] between two asks of one release.
const RELEASE_PAUSE: std::time::Duration = std::time::Duration::from_millis(20);

/// The cell's answer of a release that found the state directory's owner lock held by another descriptor.
pub(super) const RELEASE_BUSY: &str = "release: the owner lock: WouldBlock";

/// [`released_in`] with `clock` as the clock's reading and `pause` as the wait between two asks of the release. The clock is read before each wait and again behind it, and the last busy answer is returned where either reading lies at or past `limit_us`, so each further ask starts inside the limit.
pub(super) fn released_in_by(
    serial: &str,
    whole: Option<&Recorded>,
    (binder, admitted): (&dyn Steps, &AdmittedDir),
    limit_us: u64,
    mut clock: impl FnMut() -> Option<u64>,
    mut pause: impl FnMut(),
) -> Released {
    use std::os::unix::fs::MetadataExt;
    let admitted = admitted.identity();
    let mut asks = 0;
    loop {
        let named = std::fs::symlink_metadata(binder.state_dir()).ok();
        let numbers = named.map(|named| (named.dev(), named.ino()));
        if admitted.is_none() || numbers != admitted {
            return Err(RELEASED_ELSEWHERE.to_owned());
        }
        let released = release(serial, whole, binder, || limit_us);
        asks += 1;
        let busy = released.as_ref().is_err_and(|why| why == RELEASE_BUSY);
        if !busy || asks >= RELEASE_ASKS || !inside(clock(), limit_us) {
            return released;
        }
        pause();
        if !inside(clock(), limit_us) {
            return released;
        }
    }
}

/// Hands back a device whose bind this run did not complete, through `held`, the kind's steps with the admitted directory, lent open: the hand-back is a release held to that directory ([`released_in`]), which reads the directory's numbers from the lent descriptor. A run that holds no record of its bind hands nothing back.
pub(crate) fn unwound(
    device: &Device,
    standing: Standing,
    held: (&dyn Steps, &AdmittedDir),
    limit_us: u64,
) -> Result<String, String> {
    handed_back(standing, |wrote| {
        let Some(whole) = held_to(device.step, device.bound.as_ref(), wrote) else {
            let unheld = "measure holds no record of its bind: it handed nothing back, and the binding stands for stop";
            return Err(unheld.to_owned());
        };
        let serial = handed_serial(&device.serial, wrote);
        released_in(serial, Some(whole), held, limit_us)
    })
}

/// The relay of the judge for one samples file: hands `samples` to the measure judge with `inputs`, the judge inputs of its caller's arm, and returns the judge's lines of the measures in `names`, each under its target's name with `suffix` added, or what refused the run. `samples` is a whole samples file as the judge takes it: the header and the five phases in the judge's order, each phase its caller does not measure opened and closed with no row, as the capture tenure writes its own. The relay hands the judge the path it is given and checks nothing of it: a caller that records a digest of the samples hands the path of a sealed copy of those bytes, as this module's run does ([`published_sealed`]), and not a file's name in the state directory, which another writer can replace ahead of the judge's read. The capture arm passes its own inputs of a [`Judging`], with the held form of the sealing lock's directory as their state, [`CAPTURED`] and [`SUFFIX`]. [`capture_lines`] is the relay's one caller. `suffix` holds the bytes of the judge's target names alone, lowercase letters, digits and hyphens: another byte is refused ahead of the judge's run, since the suffix goes into each line's quoted target.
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

/// The capture arm's lines of a run whose arm "none" was judged: the three renamed lines of the capture samples' judge run, or what refused them. `None` where the capture arm does not stand or its samples file was not published with a sealed copy. The judge reads `copy`, that sealed copy, and not the file at its name. Past that, and ahead of the judge's run, the state directory's name must still lead to the directory the owner lock `sealing` holds, where the published file stands: a name that leads elsewhere refuses the run, with no targets copy sealed and no judge started. Then the arm's targets copy is sealed, with `seal`. The judge is handed the arm's inputs with the held form of `sealing`'s directory as their state: the cell's tool runner makes and removes its stage file under the state path it is handed, so the file stands in the locked directory, whatever the name leads to by then.
fn capture_lines(
    (judging, tools): (&Judging, &Tools),
    kind: &str,
    (captured, copy): (&Captured, Option<&Pinned>),
    clock: Clock<'_>,
    (seal, sealing): (Seal<'_>, Option<&OwnerLock>),
) -> Option<Result<Vec<String>, String>> {
    let copy = copy.filter(|_| captured.stands())?;
    if let Err(elsewhere) = binding::state_held(sealing, &judging.given.state) {
        return Some(Err(elsewhere));
    }
    let sealed = match judging.capture_by(seal) {
        Ok(sealed) => sealed,
        Err(unsealed) => return Some(Err(unsealed)),
    };
    let inputs = sealing_inputs(&sealed.inputs, sealing);
    let samples = copy.path();
    Some(relayed(
        (&inputs, tools),
        kind,
        &samples,
        clock,
        (&CAPTURED, SUFFIX),
    ))
}

/// The grain, in microseconds of the run's clock, at which the five phases' clock also reads the serving thread's processor clock: the least spacing between two readings it keeps.
pub(super) const CPU_GRAIN_US: u64 = 10_000;

/// The run's clock for the five phases, with the serving thread's processor time beside it. The five phases read their clock on the thread that polls their rig, and their spans are the cell's own, with no call of this module at a span's two readings. So a reading that lies [`CPU_GRAIN_US`] or more behind the last kept one also reads `cpu`, that thread's processor clock, and the pair is kept: one more call each grain, and none on the other readings. A pair is kept only at a reading the phases make, so two kept readings can lie any time above the grain apart. The pairs are kept in memory reserved fallibly: a refused reservation ends the keeping, every later reading is handed on unchanged, and no span states a processor time then.
pub(super) struct Metered<C, P> {
    clock: C,
    cpu: P,
    kept: Vec<(u64, u64)>,
    due_us: u64,
    /// A pair was dropped for want of memory, so the kept pairs state no span's processor time.
    short: bool,
}

impl<C: FnMut() -> Option<u64>, P: FnMut() -> Option<u64>> Metered<C, P> {
    pub(super) fn over(clock: C, cpu: P) -> Self {
        Self {
            clock,
            cpu,
            kept: Vec::new(),
            due_us: 0,
            short: false,
        }
    }

    pub(super) fn reading(&mut self) -> Option<u64> {
        self.reading_by(|kept| kept.try_reserve(1).is_ok())
    }

    /// [`reading`](Self::reading) with `reserved` as the reservation of room for one more pair.
    pub(super) fn reading_by(
        &mut self,
        reserved: impl FnOnce(&mut Vec<(u64, u64)>) -> bool,
    ) -> Option<u64> {
        let at = (self.clock)()?;
        if at >= self.due_us {
            self.due_us = at.saturating_add(CPU_GRAIN_US);
            if !self.short && !reserved(&mut self.kept) {
                (self.short, self.kept) = (true, Vec::new());
            }
            if !self.short
                && let Some(cpu) = (self.cpu)()
            {
                self.kept.push((at, cpu));
            }
        }
        Some(at)
    }

    /// The processor microseconds between the first and the last kept reading inside `begin_us..=end_us`, with the microseconds of the run's clock between those same two readings; `None` where fewer than two lie inside it, or where a pair was dropped for want of memory. The window is the interval the processor time is of. The grain bounds neither of its ends: the first kept reading inside can lie more than a grain behind `begin_us`, and the last more than a grain ahead of `end_us`, so the window can lie short of the span by more than the grain.
    pub(super) fn between(&self, begin_us: u64, end_us: u64) -> Option<Windowed> {
        if self.short {
            return None;
        }
        let inside = |(at, _): &&(u64, u64)| (begin_us..=end_us).contains(at);
        let first = self.kept.iter().find(inside)?;
        let last = self.kept.iter().rev().find(inside)?;
        (first.0 < last.0).then(|| Windowed {
            cpu_us: last.1.saturating_sub(first.1),
            window_us: last.0 - first.0,
        })
    }
}

/// The operation and the outcome of one row of a samples text, by the cell's own words for each; `None` for a line whose fourth and seventh fields are no such words. The outcomes it knows are a hit, a miss, an acknowledgment, a refusal and each outcome the cell's form lists as a failed get (`cell_form::failed_gets`), so a get that ended mismatched is read as the cell spells it where the cell holds that outcome.
fn row_of(line: &str) -> Option<(Op, Outcome)> {
    use Outcome::{Acked, Hit, Miss, Refused};
    fn quoted(field: &str) -> Option<&str> {
        field.strip_prefix('"')?.strip_suffix('"')
    }
    let mut fields = line.strip_prefix('[')?.strip_suffix(']')?.split(',');
    let (op, outcome) = (quoted(fields.nth(3)?)?, quoted(fields.nth(2)?)?);
    let op = [Op::Get, Op::Fill, Op::Invalidate]
        .into_iter()
        .find(|known| known.word() == op)?;
    let outcome = [Hit, Miss, Acked, Refused]
        .iter()
        .chain(super::cell_form::failed_gets())
        .copied()
        .find(|known| known.word() == outcome)?;
    Some((op, outcome))
}

/// The count of the rows each closed span of the samples text `text` sampled, with the span's phase as the text spells it, in the text's order: the rows between a span's opening line and its closing one. A line there that names no operation and outcome of the cell's is a row of `completed` alone, a row whose outcome is a word that [`row_of`] does not know among them. A span with no closing line gives no count.
pub(super) fn counted(text: &str) -> Vec<(&str, Counted)> {
    let mut closed = Vec::new();
    let mut open: Option<(&str, Counted)> = None;
    for line in text.lines() {
        let phased = (line.strip_prefix("{\"phase\":\"")).and_then(|rest| rest.split_once('"'));
        match open.as_mut() {
            None => {
                if let Some((phase, rest)) = phased
                    && rest.starts_with(",\"begin_us\":")
                {
                    open = Some((phase, Counted::default()));
                }
            }
            Some((phase, rows)) => {
                let closes = |(named, rest): (&str, &str)| {
                    named == *phase && rest.starts_with(",\"end_us\":")
                };
                match (phased.is_some_and(closes), row_of(line)) {
                    (true, _) => closed.extend(open.take()),
                    (false, Some((op, outcome))) => rows.row(op, outcome),
                    (false, None) => rows.completed += 1,
                }
            }
        }
    }
    closed
}

/// For the arm "none", `saturated` returns `Some` when `samples` holds a closed saturation span and `spans` holds a saturation entry. The saturation entry of the list that [`phased`] gives supplies `rows` and `length_us`, so the samples' rows are counted once for both. `cpu_between` gives the optional `cpu` value for the span's two readings in `samples`.
pub(super) fn saturated(
    samples: &Samples,
    spans: &[Phased],
    cpu_between: impl FnOnce(u64, u64) -> Option<Windowed>,
) -> Option<Saturated> {
    let read = samples.spanned("saturation")?;
    let stated = spans.iter().find(|span| span.phase == "saturation")?;
    Some(Saturated {
        rows: stated.rows,
        length_us: stated.length_us,
        cpu: cpu_between(read.begin_us, read.end_us),
        cpu_grain_us: CPU_GRAIN_US,
    })
}

/// For the arm "none", `phased` returns one entry of `RECORD`'s `spans` per closed phase span, in the phases' order. Each entry's `length_us` is the microseconds between the span's opening and closing readings. In one pass over the samples' text, [`counted`] counts the rows within each span, the refused and the failed fills beside the gets. The saturation entry supplies `rows` and `length_us` to [`saturated`]. The list is empty where the samples closed no span.
pub(super) fn phased(samples: &Samples) -> Vec<Phased> {
    let closed = counted(samples.text());
    let phased = |phase: &&'static str| {
        let span = samples.spanned(phase)?;
        let (_, rows) = closed.iter().find(|(named, _)| named == phase)?;
        Some(Phased {
            phase,
            length_us: span.end_us.saturating_sub(span.begin_us),
            rows: *rows,
        })
    };
    PHASES.iter().filter_map(phased).collect()
}

/// What the end of a run judges with: the run's inputs and kind, the pinned tools, the owner lock the samples files were published under, the sealed copy of the arm "none"'s samples, the run's limit, the workload's open-loop rate, the plan's restart span, the arm "none"'s saturation span and closed spans, and the seal of an arm's targets copy.
pub(super) struct End<'e> {
    pub(super) inputs: &'e Inputs,
    pub(super) kind: &'e str,
    pub(super) tools: &'e Result<Tools, String>,
    pub(super) sealing: Option<&'e OwnerLock>,
    /// The sealed copy of the arm "none"'s samples file as it was published, which that arm's judge reads and whose digest `RECORD` states; `None` where the file was not published.
    pub(super) samples: Option<&'e Pinned>,
    pub(super) limit_us: u64,
    pub(super) rate: u64,
    /// The plan's restart span in seconds, against which `RECORD` reads whether the first recovered hit was seen.
    pub(super) restart_span_s: u64,
    pub(super) saturation: Option<Saturated>,
    /// The arm "none"'s closed spans, in the phases' order, which `RECORD` states under `spans`.
    pub(super) spans: &'e [Phased],
    pub(super) seal: Seal<'e>,
}

impl End<'_> {
    /// The run's end from both arms. The cell's own end decides the exit and the arm "none"'s lines from `ran`, `released` and `provenance`, and runs the judge over the sealed copy of the first samples file, `samples`, between two checks of the state directory, with the tools' recheck behind it. `RECORD` states that copy's digest for the arm "none" and the capture copy's for the capture arm, so each judge's lines are of the bytes whose digest the record states. Only behind an end with exit 0, and where `capture` stands with its samples file published, the judge runs over the capture samples' sealed copy as well, through [`End::capture_judged`]: a refusal of that run, a late end included, is the capture arm's alone and stands in `RECORD`'s `capture`. `capture`'s record goes into `RECORD` whatever the run's end. A run takes the two halves apart, [`none_judged`](Self::none_judged) and [`capture_amended`](Self::capture_amended), and publishes the capture samples between them.
    pub(super) fn judged(
        &self,
        ran: Result<&Ran, String>,
        capture: Option<(&Captured, Option<&Pinned>)>,
        released: Released,
        provenance: Provenance,
    ) -> Ended {
        let (ended, judging, install_run) = self.none_judged(ran, released, provenance);
        self.capture_amended(ended, judging.as_ref(), capture, install_run)
    }

    /// The first half of [`judged`](Self::judged): the cell's own end over the arm "none", with its judge run and that run's checks, and the judge inputs that run made. The inputs are returned wherever that run sealed the arm's copy, also where the judge or a check behind the seal then refused the arm: an end with exit 0 is one whose judge run and checks passed. The judge reads the sealed copy of the arm "none"'s samples, and the record's `samples_sha256` is that copy's own digest, or null where there is none. Of the targets file it seals the arm "none"'s copy alone, ahead of the judge's run. The judge is handed that arm's inputs with the held form of the sealing lock's directory as their state, so the stage file of its run is made and removed in the locked directory, whatever the state directory's name leads to; the checks around the run read the name. No step of the capture arm stands in it, so a run can publish the capture samples behind it: what that publication and the seal of the capture arm's copy take of the run's time, and a failure of either, are then the capture arm's alone.
    pub(super) fn none_judged(
        &self,
        ran: Result<&Ran, String>,
        released: Released,
        provenance: Provenance,
    ) -> (Ended, Option<Judging>, usize) {
        let (inputs, limit_us) = (self.inputs, self.limit_us);
        let (copy, install_run) = (self.samples, provenance.install_run);
        // The record states the digest of the sealed copy that the judge reads, whatever its caller stated.
        let provenance = Provenance {
            samples_sha256: copy.map(|copy| copy.sha256().to_owned()),
            ..provenance
        };
        let (mut now, mut after) = (clock_us, clock_us);
        let mut judging = None;
        let judge = || {
            let judge = || {
                // The guard runs no judge where no copy was kept.
                let copy = copy.ok_or_else(|| "no sealed copy of the samples".to_owned())?;
                let tools = self.tools.as_ref().map_err(Clone::clone)?;
                // The inputs stand from the seal on, so the record states the ids of a copy that was sealed also where the judge's run or a check behind it refuses the arm.
                let of = judging.insert(Judging::sealed_by(inputs, self.seal)?);
                binding::state_held(self.sealing, &inputs.state)?;
                let clock: Clock<'_> = (&mut now, limit_us);
                // The cell's tool runner makes and removes its stage file under the state path it is handed: the held form of the sealing lock's directory keeps that file in the locked directory, and the checks around the run read the name.
                let held = sealing_inputs(&of.none, self.sealing);
                let lines = judged((&held, tools), self.kind, &copy.path(), clock)?;
                binding::state_held(self.sealing, &inputs.state)?;
                tools.unchanged((&mut now, limit_us))?;
                Ok(lines)
            };
            guarded(copy.is_some(), judge, &mut after, limit_us)
        };
        let ended = ended((inputs, self.kind), ran, released, judge, provenance);
        (ended, judging, install_run)
    }

    /// The second half of [`judged`](Self::judged): the capture judge's run behind an arm "none" that ended with exit 0 and sealed `judging`, and what the case adds to `RECORD`: the capture arm's member and, under `arms`, the ids each arm relayed and the ids it owes, which are those of the copies `judging` sealed or, with no targets file, the kind's own rows.
    pub(super) fn capture_amended(
        &self,
        ended: Ended,
        judging: Option<&Judging>,
        capture: Option<(&Captured, Option<&Pinned>)>,
        install_run: usize,
    ) -> Ended {
        let judged = match (ended.exit, judging, self.tools, capture) {
            (0, Some(judging), Ok(tools), Some(arm)) => self.capture_judged((judging, tools), arm),
            _ => None,
        };
        // The record states the digest of the sealed copy that the capture judge reads.
        let stated = capture.map(|(captured, copy)| (captured, copy.map(Pinned::sha256)));
        // The ids each arm owes: those of the copies this end sealed, behind the capture judge's run, which seals that arm's copy. An end that sealed no copy of a targets file owes none it can state, and a run with no targets file owes the kind's own rows.
        let owed = match (judging, &self.inputs.targets) {
            (Some(judging), _) => judging.owed(self.kind),
            (None, None) => Owed::plain(self.kind),
            (None, Some(_)) => Owed::default(),
        };
        let driven = Driven {
            saturation: self.saturation,
            spans: self.spans.to_vec(),
            owed,
            restart_span_s: self.restart_span_s,
            rate: self.rate,
            install_run,
        };
        amended(ended, stated, judged.as_ref(), driven)
    }

    /// The capture arm's judge run, behind an arm "none" whose own judge run and checks have ended: the lines of [`capture_lines`], which checks the state directory's name and seals the arm's targets copy ahead of the judge's run, where behind that run the state directory is still the held one, the tools are unchanged and the run's limit has not passed, and what refused them otherwise. The arm "none"'s verdict stands whatever this returns.
    fn capture_judged(
        &self,
        (judging, tools): (&Judging, &Tools),
        arm: (&Captured, Option<&Pinned>),
    ) -> Option<Result<Vec<String>, String>> {
        let (inputs, limit_us) = (self.inputs, self.limit_us);
        let mut now = clock_us;
        let clock: Clock<'_> = (&mut now, limit_us);
        let held = (self.seal, self.sealing);
        let lines = capture_lines((judging, tools), self.kind, arm, clock, held)?;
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

/// The kind's steps for the bind, the tenure, the release and the hand-back of a run behind its admission: the steps of `gated`, the kind's gate, over `resolved`, the state path that the admission's owner lock resolved, in place of the operator's spelling that the gate was built from. The cell's bind checks that path under the admission's lock ahead of the binder's work, the tenure takes its lock by it, and the release reads it against the admitted directory's numbers ([`released_in`]): the path that is checked and the path the binder opens are one, where the operator's spelling can lead to another directory by then. The kind gate ahead of it keeps the operator's spelling; the admission is handed the guard's held form ([`AdmittedDir::admitting`]) and compares the operator's spelling with the guarded directory inside its probe.
pub(super) fn steps_behind(gated: &Io2, resolved: &Path) -> Io2 {
    Io2::over(Binder::new(Reads::host(gated).clone(), resolved.to_owned()))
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
    // A targets file that gives no copies is refused here, ahead of the bind, as the run's end would refuse it, and so is one whose kind is not the workload's, which the judge would refuse behind both arms. The read stands behind the check of the PID namespace, where the sealed copy's path names this process's own descriptor.
    let preflight = Judging::of(&inputs).and_then(|judging| judging.of_kind(&workload.kind));
    if let Err(reason) = preflight {
        return usage(&format!("KESTRIKE_CELL_TARGETS: {reason}"));
    }
    let binder = match gate(var, host, &inputs.state, &workload.kind) {
        Ok(binder) => binder,
        Err(status) => return status,
    };
    let manifest = Manifest::read(&inputs.wc_manifest, 0);
    if let Err(reason) = settled(&inputs.state, 0) {
        return usage(&reason);
    }
    // The run's guard is taken ahead of the admission, so a run that it refuses takes no owner lock, and the admission is held to the guarded directory and to that directory's identity record, ahead of the retirement that acts through the lock's descriptor. The guarded directory stays open to the run's end: its numbers hold the tenure's lock and the sealing lock of the run to it. The inputs are held against the directory the admission's lock holds inside its probe, ahead of every change the admission makes there, and the stop mark is read through the lock's descriptor behind them, ahead of the device's discovery.
    let held_refused = std::cell::Cell::new(None);
    let read = unmarked(Reads::host(&binder), |lock| {
        device(&inputs.base(), &binder, lock)
    });
    let probe = probing(var, &inputs, &held_refused, read);
    let entry = entered_with(var, &inputs, 0, probe);
    if let Some(name) = held_refused.get() {
        return usage(name);
    }
    let (admitted, Admission { device, lock, left }) = match entry {
        Ok(entered) => entered,
        Err(reason) => return usage(&reason),
    };
    // Before retirement, `retired_input` checks for path and device/inode matches in the admitted directory. For `Unsynced::Elsewhere`, the driver preserves the `identity-unsynced` cut.
    if let Some(name) = retired_input(var, &inputs, &lock, &left) {
        return usage(name);
    }
    // The run's identity line, which the admission read the locked directory's record against; the final lock is held to it again, so a run whose directory does not state it publishes nothing.
    let line = record::identity(&inputs.base(), &device.serial, &device.namespace);
    // The identity claim under the admission's lock, the record's entry and what stands at the claim mark's name; the final lock is held to the same. A claim that cannot be read refuses the run here, ahead of the retirement of an earlier run's files and of the bind.
    let claim = match left.claim(&lock) {
        Ok(claim) => claim,
        Err(reason) => return usage(&reason),
    };
    let inputs = Inputs {
        state: lock.0.state_dir().to_owned(),
        ..inputs
    };
    // Behind the admission the bind, the tenure, the release and the hand-back go through the path the admission's lock resolved, which the inputs now hold, and not through the operator's spelling the gate was built from.
    let binder = steps_behind(&binder, &inputs.state);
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
    let mut spans: Vec<Phased> = Vec::new();
    let unbound = |why: String, standing: Standing| Concluded {
        ran: Err(why),
        released: unwound(&device, standing, (&binder, &admitted), limit_us),
        teardown: None,
        unstopped: false,
        unproven: false,
    };
    let held = binding::held_state(&lock);
    let (retired, earlier) = retired_earlier(&held, &device.boot, left, standing_of(device.step));
    let outputs = Outputs::under(&lock);
    // Behind a sweep that ran whole the run publishes under none of the retired names ahead of its seal, also where the unsynced identity refuses the run behind that sweep. A run whose pin of the three names was not read is cut here, ahead of the limit's check and the bind: every seal is held to the pin, so it could publish nothing behind its arms.
    let Concluded {
        ran,
        released,
        teardown,
        unstopped,
        unproven,
    } = match earlier
        .and_then(|()| pin_read(outputs.as_ref(), device.step))
        .and_then(|()| timely(&mut now, limit_us, &device, lock))
        .and_then(|lock| {
            let tools = runnable(&tools, device.step)?;
            let manifest = approved(&manifest, device.step)?;
            let clock: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut now, limit_us);
            let binding = bind(&device, manifest, &binder, lock, clock, &inputs.base())?;
            Ok((binding, tools))
        }) {
        Ok((binding, tools)) => {
            // The cell's tool runner makes and removes the tape tool's stage file under the state path it is handed: the held form of the admitted directory keeps that file in the admitted directory, whatever stands at its name.
            let staging = Inputs {
                state: admitted.held(),
                ..inputs.clone()
            };
            let tape = taped(
                (&staging, tools),
                (&workload.kind, &workload_sha256),
                (workload.tape_rows(), workload.tape_bytes()),
                (&mut now, limit_us),
            );
            let tape = tape.and_then(|tape| tools.unchanged((&mut now, limit_us)).map(|()| tape));
            let ran = staged(tape, &mut now, limit_us, |tape| {
                let plan = workload.sized(&plan, tape).map_err(Untenured::refused)?;
                // Where the admitted directory's numbers cannot be read, `tenured` refuses the tenure by its own argument, ahead of every step that takes these values.
                let of = tenures(
                    (&inputs.state, admitted.identity()),
                    &binding,
                    &plan.shape,
                    (&inputs.run, inputs.cycle),
                    plan.limit_us,
                    &device.boot,
                    &binder,
                );
                let generated = &mut provenance.generator;
                let run = |volume: &mut Volume<'_, '_>| {
                    let capture = captured(volume, &inputs.state, &plan, tape, clock_us);
                    let mut metered = Metered::over(clock_us, thread_cpu_us);
                    let none = volume.benched(|bench| {
                        let clock = || metered.reading();
                        gated(bench, &inputs.state, &plan, tape, clock, None)
                    });
                    let between = |begin_us, end_us| metered.between(begin_us, end_us);
                    let spans = phased(&none.samples);
                    let saturation = saturated(&none.samples, &spans, between);
                    let (buffer, seed) = (plan.shape.values().buffer_bytes, tape.header().seed);
                    let clock: Clock<'_> = (&mut clock_us, plan.limit_us);
                    *generated = generator(&none.samples, buffer, seed, clock);
                    Arms {
                        capture,
                        none,
                        saturation,
                        spans,
                    }
                };
                tenured(
                    &of,
                    &mut provenance.io,
                    &mut custody,
                    Some(admitted.descriptor()),
                    run,
                    Arms::last_session,
                )
            });
            let ran = ran.map(|(arms, stopped)| {
                capture = Some(arms.capture);
                saturation = arms.saturation;
                spans = arms.spans;
                (arms.none, stopped)
            });
            // The release goes through the binder's state path, the one the admission's lock resolved, so it is held to the admitted directory directly ahead of its start.
            let held: (&dyn Steps, _) = (&binder, &admitted);
            concluded(ran, || {
                released_in(&device.serial, Some(&binding), held, limit_us)
            })
        }
        Err((why, standing)) => unbound(why, standing),
    };
    admitted.cycle_freed();
    (provenance.teardown, provenance.unstopped) = (teardown, unstopped);
    let outputs = outputs.ok();
    // The run seals only in the directory it was admitted in. A lock in custody is the tenure's own, which the tenure held to that directory at its bind; a tenure with every stop proven released its lock, so the lock is taken again through the admitted directory's descriptor, where the name still leads there and no other run wrote a retired name or a mappings record in between.
    let custody =
        custody.or_else(|| resealed(&inputs.state, &admitted, (retired, outputs.as_ref())));
    // The lock the run ends with stays with it to its end. The run publishes under it only where the three names stand as pinned, none of the names it retired stands and the directory still states this run: a lock in custody was taken again behind the bind's release, as the lock taken again here was behind the tenure's.
    let sealing = custody;
    let pinned = untouched(sealing.as_ref(), outputs.as_ref());
    let publishing = publishing_as(pinned, retired, &line, &claim);
    // The arm none's samples are published with a sealed copy of the same bytes, which that arm's judge reads and whose digest the record states.
    let copy = match (&ran, publishing) {
        (Ok(ran), Some(lock)) => {
            published_sealed(Some(lock), SAMPLES, ran.samples.text(), &Pinned::of)
        }
        _ => None,
    };
    let ran = ran.map(shed);
    provenance.load_end = load();
    provenance.limit_reached = !inside(clock_us(), limit_us);
    let end = End {
        inputs: &inputs,
        kind: &workload.kind,
        tools: &tools,
        sealing: sealing.as_ref(),
        samples: copy.as_ref(),
        limit_us,
        rate: plan.rate,
        restart_span_s: plan.restart_span_s,
        saturation,
        spans: &spans,
        seal: &Pinned::of,
    };
    let none = ran.as_ref().map_err(Clone::clone);
    let (ended, judging, install_run) = end.none_judged(none, released, provenance);
    // The capture samples are published behind the arm none's verdict, with their sealed copy, so the publication and the seal spend none of that judge's time. Their text is held until here, through that judge's run; the plan's samples limit bounds it. The copy lives to the run's end, past its judge's exit.
    let captured_copy =
        (capture.as_mut()).and_then(|captured| shed_capture(publishing, captured, &Pinned::of));
    let arm = (capture.as_ref()).map(|captured| (captured, captured_copy.as_ref()));
    let ended = end.capture_amended(ended, judging.as_ref(), arm, install_run);
    let locked = publishing.is_some();
    let sealed_in = sealing_inputs(&inputs, sealing.as_ref());
    let hold = || {
        if unproven {
            let boot = || Some(device.boot.clone());
            mark_written(&sealed_in.state, boot, || std::thread::sleep(MARK_PAUSE));
        }
    };
    let exit = finished_sealed(&sealed_in, ended, locked, &mut Printed, hold);
    parted(sealing, unstopped);
    exit
}

/// A writer over `out` that keeps, in `failed`, the kind of the first error that a write or a flush of `out` returned: whether a line the run's end handed it was not delivered.
struct Delivering<'o, W> {
    out: &'o mut W,
    failed: &'o std::cell::Cell<Option<std::io::ErrorKind>>,
}

impl<W> Delivering<'_, W> {
    /// `result` as it was returned, with the kind of its error kept where it is the first.
    fn kept<T>(&self, result: std::io::Result<T>) -> std::io::Result<T> {
        if let (Err(error), None) = (&result, self.failed.get()) {
            self.failed.set(Some(error.kind()));
        }
        result
    }
}

impl<W: std::io::Write> std::io::Write for Delivering<'_, W> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let written = self.out.write(bytes);
        self.kept(written)
    }

    /// The whole write goes through `out`'s own, so its error is kept also where `out` took no byte and returned none.
    fn write_all(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        let written = self.out.write_all(bytes);
        self.kept(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        let flushed = self.out.flush();
        self.kept(flushed)
    }
}

/// The repair of the published record of a run whose lines or `RECORD` were not delivered: `record` is the record the run's seal was handed, and `kind` the kind of the error that the write returned. It renames no file over the record's name and unlinks nothing by that name. [`removed_as_read`] opens the entry at the record's name once and removes it only as the file whose bytes it read as the published record, at the name and again behind its taking aside, over each of the two cells the module is built with; an entry of other bytes and a name with no entry stay as they stand, and the repair ends there with no line said; an entry that is no regular file stays as well, and the removal returns an error for it. The amended record, with `exit` 1, `measures` 0, `verdict` null and `undelivered` with `kind`, is then installed by [`state::lodged`], which links it only onto a vacant name, so an entry that another writer puts at the name behind the byte read is neither unlinked there nor written over, ahead of the removal as between the removal and the install. One that arrives between the removal's check of the entry and its taking aside is taken aside in the record's place and returned to the name; where its return fails it stays at the aside name, the removal returns an error, and the amended record is installed where the name is then vacant, with no line said. An entry of equal bytes that another writer put there ahead of the read is not told from the run's own. Where the removal returned no error and the install did not complete, the name holds the entry that stood there by then, no record of the run, or the amended record where the install's error followed its link, and the command says in one line on its error stream that the record was removed and its amended record was not installed. Where the removal returned an error and a regular file still stands at the name, one that the run could not read or take aside among them, the amended record is not installed over it, and the line says that a record of exit 0 can stand at that name. Where the removal returned an error, the amended record is not installed and the name then reads as vacant or as an entry that is no regular file, no record of exit 0 stands at the name, and the command says the line of a record that was removed and whose amended record was not installed: a removal whose unlink ran and whose directory sync returned the error, behind which the install fails ahead of its link, ends so, with no record of the run at the name, and so does a removal that met an entry that is no regular file, which the install then finds at the name. So the command says one of the two lines wherever the removal removed the record or returned an error and the amended record is not installed. Two limits of the removal and the install stand: the removal takes the entry aside to a name of this process in the state directory and unlinks it there behind its second read, so a file that another writer puts at that aside name between the check of the entry there and the unlink is unlinked in the entry's place; and where the removal returned an error behind its taking aside and the install returned one behind its link, the name holds the amended record and the line is given all the same, on the side of the warning.
fn undelivered(state: &Path, mut record: Value, kind: std::io::ErrorKind) {
    let published = format!("{record}\n");
    let own = |bytes: &[u8]| bytes == published.as_bytes();
    let removed = removed_as_read(state, record::RECORD, state::TEXT_LIMIT, own);
    if matches!(removed, Ok(false)) {
        return;
    }
    record["exit"] = 1.into();
    record["measures"] = 0.into();
    record["verdict"] = Value::Null;
    record["undelivered"] = format!("{kind:?}").into();
    let amended = format!("{record}\n");
    let uninstalled = match state::lodged(state, record::RECORD, amended.as_bytes()) {
        Ok(true) => return,
        Ok(false) => "an entry stands at that name".to_owned(),
        Err(error) => format!("{:?}", error.kind()),
    };
    let name = state.join(record::RECORD);
    let cleared = || match std::fs::symlink_metadata(&name) {
        Ok(entry) => !entry.is_file(),
        Err(unread) => unread.kind() == std::io::ErrorKind::NotFound,
    };
    match removed {
        Err(unremoved) if !cleared() => said::said(format_args!(
            "measure: {}: the record of a run whose lines were not delivered was neither amended nor removed, {:?}: a record of exit 0 can stand at that name",
            record::RECORD,
            unremoved.kind()
        )),
        _ => said::said(format_args!(
            "measure: {}: the record of a run whose lines were not delivered was removed and its amended record was not installed, {uninstalled}",
            record::RECORD
        )),
    }
}

/// The run's end through the cell's `finished_held`, with the final seal kept off an entry at the record's name that is no regular file. The cell's seal publishes the record under the owner lock and, where its publications fail, removes the entry at the record's name. Its publication refuses an entry there that is no regular file ahead of any write, so that removal would unlink an entry the seal never wrote: one that the retirement of an earlier run's files refused and left for its writer. Where such an entry stands at the name in `sealed_in`'s state directory, or the name cannot be read, the seal runs as one that holds no lock: it writes nothing and removes nothing, and the printed record states the end as unsynced, in the word of a seal with no lock, though the run holds one. The entry is read once, ahead of the seal: one that another writer puts at the name between that read and the seal's own is not seen. A regular earlier record is replaced by the run's record, as the cell's seal replaces it, also where the retirement was refused for another name.
///
/// The cell's end publishes the record and then prints the lines and `RECORD`, so the published record is written ahead of the output's delivery. The record states `undelivered` as null, and the cell's end is handed a writer that keeps whether a write of a line or of `RECORD` failed ([`Delivering`]). Where one failed and the run published its record, [`undelivered`] replaces the published record, directly behind the print and ahead of `hold`, by one amended to exit 1 with the error's kind under `undelivered`: it removes the entry as the file whose bytes it read as the published record and installs the amended record on a vacant name, and keeps an entry of other bytes and one that another writer puts at the name, within the limits its own doc states. A run whose lines and `RECORD` were delivered publishes its record once. A regular file at the name that [`undelivered`] cannot read or cannot take aside stays: the removal returns an error, the amended record is not installed over it, and the command reports in one line on its error stream that a record of exit 0 can stand at the name. A record of exit 0 with `undelivered` null also stands where the process is ended between the record's publication and the end of that repair. The cell's runner holds such a run to its exit status and its lines.
pub(super) fn finished_sealed(
    sealed_in: &Inputs,
    mut ended: Ended,
    locked: bool,
    out: &mut impl std::io::Write,
    hold: impl FnOnce(),
) -> i32 {
    let named = std::fs::symlink_metadata(sealed_in.state.join(record::RECORD));
    // A name that cannot be read counts as standing, as in every other check of the run's names.
    let free = match named {
        Ok(entry) => entry.is_file(),
        Err(error) => error.kind() == std::io::ErrorKind::NotFound,
    };
    let sealing = locked && free;
    ended.record["undelivered"] = Value::Null;
    let record = ended.record.clone();
    let failed = std::cell::Cell::new(None);
    let mut delivering = Delivering {
        out,
        failed: &failed,
    };
    let held = || {
        // A seal that holds no lock published nothing, so there is no record to amend.
        if let (Some(kind), true) = (failed.get(), sealing) {
            undelivered(&sealed_in.state, record, kind);
        }
        hold();
    };
    finished_held(sealed_in, ended, sealing, &mut delivering, held)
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
