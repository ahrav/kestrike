//! The tenure with an open suffix log: its cold open over a rig, the opening of its log over a store of its own, and its shut. The open makes the cell's cold steps in the cell's order: a case over the simulated rig holds a tenure of this module with no log open, whose plan's layout is the cell's, to the device commands of a cold tenure of the cell.
//!
//! - PUBLISH-BEFORE-SUFFIX: [`Tenure::log`] runs one capture pass over the tenure's membership, writes and reads back its checkpoint units and publishes it to the store, and asks for the suffix's opening only behind that Publish's `Ok`, so the opening is asked over a record that names a checkpoint. An opening whose log then reads not open returns a cut: the suffix stands recorded in the store where the opening reached its reservation, and where the placement's one try of the capture mutex did not take it the record names the checkpoint alone.
//! - NO-WARM-SUCCESSOR: the open retires the owner file and the device's authorization that stand at its start, ahead of the attach, and the tenure writes neither. An open of the device by the cell that finds what this tenure left takes the cell's cold arm over the roots this tenure wrote, which record its plan's prefix: where that prefix is another than the cell's, the cold arm is refused `FormatMismatch` until the device is zeroed. An owner file that another writer puts into the state directory behind the retirement is not the tenure's to prevent.
//! - HELD-DIRECTORY: under the owner lock of its state directory the open admits that directory in the held form, by the io2 case's [`held_form`], so its overlap check and its retirement of the owner file act in the directory the lock holds, whatever takes that directory's name behind the admission, and the tenure keeps that form for every later read or write of its state ([`Tenure::dir`]). The path leads to the locked directory while the lock lives, and on a thread that holds the lock's descriptor at its number; the tenure borrows the lock, so the lock outlives the tenure. Where the cell's binding file stands in its start form the held form is the lock's state path, a name, and each step goes by that name.
//! - STORAGE-OF-ITS-PLAN: the open builds the tenure's storage from its plan into a [`Holder`] that its caller hands empty, as the cell's open builds its storage from the shape, and the tenure keeps that plan's bounds and the ordered classes of its shape. The holder hands its storage to no caller, so between the build and the attach no code of the open's caller reaches it. The open, the frame, the log's opening, the check behind a run and the operations take no storage, no bound and no class beside the plan: the gate, the draw, the retirement and the attach meet the storage of the plan that sized the layout, the log's opening and the check behind a run take the tenure's bounds, and the operations take the tenure's classes. The readings of a log ([`logged`], [`journal`]) and the policy of the first pass take the storage they read.
//!
//! `Capped` forwards the driver's latched loss and `LossWord`. When [`tenured`] checks `is_lost` after a run, it can detect a loss the driver latched while idle. A `DeviceGone` submit refusal also marks the volume lost.

use std::cell::{Cell, OnceCell};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::super::PATIENCE;
use super::super::cell::binding::{OwnerLock, area, begin_replay, format, seal, window_open};
use super::super::cell::ops::Class;
use super::super::cell::owner::{
    CellRig, Cut, EVENTS, Overlap, Refused, idle, overlap, revoke, variant, zero as zero_shape,
};
use super::super::cell::state;
use super::super::io2::tenure::held_form;
use super::layout::{AGED_NS, FIRST_NS, POLLS_A_NS, Planned};
use super::tenure_form;
use crate::failover::records::{Layout, ShardRecord};
use crate::failover::retire::Target;
use crate::storage::checkpoint::{
    Checkpoint, PossiblyNamed, StagedCheckpoint, SuffixBounds, publish,
};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::recovery::suffix::SuffixLog;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store::{Client, Read};
use crate::storage::store_tests::record;
use crate::storage::warm_cycle::{Captured as Checkpointed, Patience, Rig, RigVolume};
use crate::storage::{
    CaptureConfig, CaptureEntry, CaptureError, CapturePolicy, CommandTable, DeviceRange, Disk,
    EngineBudget, IO_UNIT, MetadataOutcome, PersistenceProfile, PoolKind, QuiesceProgress,
    ReadEvent, Readiness, ServingAuthority, Session, Storage, Terminal, UnitDone, UnitRefused,
};

/// One reading of an open suffix log: the records it appended, the blocks it sealed and the blocks of them the volume wrote.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Logged {
    pub(crate) records: u64,
    pub(crate) sealed: u64,
    pub(crate) written: u64,
}

/// The reading of `storage`'s suffix log, or `None` where the log is not open, the storage is no longer live or one try of the capture mutex does not take it. The reading changes no content of the log and publishes no due time to the volume's writer. It takes the capture mutex by that one try and holds it for its own length, the mutex that a fill's publication takes within its bounded tries and a fill's settle by one try: a publication that found it held through its tries would be refused, and a settle that found it held leaves its fills for the next settle. No code of this module reads the log on another thread than its operations'.
pub(crate) fn logged(storage: &Storage<TestPlatform>) -> Option<Logged> {
    let capture = storage.live_pool()?.capture_lock().ok()?;
    read(&capture.suffix).1
}

/// The state of a tenure's suffix log at one try of the capture mutex.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Journal {
    /// The log is open: a fill's publication appends its record.
    Open,
    /// The log opened and is no longer open: it closed behind its opening, as a poisoned capture mutex closes it with its open block dropped. A fill's publication is refused.
    Closed,
    /// The log never opened. Where nothing requires it a fill's publication records nothing, as in the cell's tenure. A capture pass can hold it required for the pass's own length, and a cut's proof leaves it required from then on, as an opening that is refused behind its proof does: a fill's publication is refused while either stands, and a fill published ahead of it settles as the cell's fills do. An opening refused ahead of the proof leaves the log unrequired once its pass has ended.
    Unopened,
}

/// The state of `storage`'s suffix log, or `None` where the storage is no longer live or one try of the capture mutex does not take it. The try is the one a membership change makes: on a poisoned mutex it closes the log, as that change would.
pub(super) fn journal(storage: &Storage<TestPlatform>) -> Option<Journal> {
    journal_read(storage).map(|(state, _)| state)
}

/// [`journal`] with the reading of the log where it is open, both from the one take of the capture mutex: a settle that takes the mutex for the log's state reads the log's blocks by no second take.
pub(super) fn journal_read(storage: &Storage<TestPlatform>) -> Option<(Journal, Option<Logged>)> {
    let capture = tenure_form::membership(storage.live_pool()?).ok()?;
    Some(read(&capture.suffix))
}

/// What ends a span whose tenure's clock has moved as far as it may: one reading short of [`AGED_NS`]. The poll that sets that last reading latches it in the tenure's [`Clock`], and a rig that counts its polls there reports it from that poll on as a read failure of its own, whoever reads the clock behind it.
pub(super) const AGED: &str =
    "clock: the tenure's clock stands one reading short of its log's flush interval";

/// Sets the clock of a tenure's `storage` to the reading of `polls` counted polls at `polls_a_ns` polls a nanosecond: [`FIRST_NS`] and one nanosecond for each `polls_a_ns` of them. Every later sample of that clock reads so until a later call, whether or not a sample was taken in between: the reading is the count's own and rests on no earlier sample. A reading at or past [`AGED_NS`], at which a block that opened at the storage's first reading would reach the flush interval, is not set. Returns whether the clock can move behind this reading: `false` once the reading is the last one the clock gives, one short of [`AGED_NS`], or lies past it.
///
/// The storage of a tenure is built on a clock that stands still, and each road of the module that calls this nowhere keeps it so. Its callers are [`Clock::poll`], with the tenure's one count, and [`Clock::set`], the cases' own. On a clock that moves so the volume's writer tries again, at a later poll, a stage that took no block for want of a buffer or of the share's room, where the standing clock leaves that block and each block behind it unwritten for the rest of the tenure. No block reaches its age on it: the flush interval of the plan's bounds lies above every reading the clock gives.
fn tick(storage: &Storage<TestPlatform>, polls: u64, polls_a_ns: u64) -> bool {
    let reading = FIRST_NS.saturating_add(polls / polls_a_ns.max(1));
    if reading < AGED_NS {
        storage.platform.ticks(&[Some(reading)]);
    }
    reading.saturating_add(1) < AGED_NS
}

/// The clock of one tenure, as the one count that sets it: each step of the paced rig over the tenure's pass and each step of the check behind a run ([`Tenure::whole`]) counts itself here, ahead of its poll of the volume, and the storage's clock reads [`FIRST_NS`] and one nanosecond for each [`POLLS_A_NS`] polls of the count. Both roads move the clock by that one rule, and the check goes on at the poll where the pass's rig stopped, wherever in a nanosecond's polls that was: a stage that the volume's writer set to try again a nanosecond on, at the last polls of a pass, comes due in the check's steps as it would in the pass's. No other road of the module moves a tenure's clock.
#[derive(Debug)]
pub(crate) struct Clock {
    polls: Cell<u64>,
    /// The polls that move the clock by one nanosecond: [`POLLS_A_NS`], and another number for a case that holds a tenure to it ([`Clock::set`]).
    polls_a_ns: Cell<u64>,
    /// A poll set the last reading the clock gives.
    aged: Cell<bool>,
}

impl Clock {
    fn new() -> Self {
        Self {
            polls: Cell::new(0),
            polls_a_ns: Cell::new(POLLS_A_NS),
            aged: Cell::new(false),
        }
    }

    /// The polls counted over the tenure.
    pub(crate) fn polls(&self) -> u64 {
        self.polls.get()
    }

    /// Whether a poll set the last reading the clock gives: a rig that counts its polls here reports [`AGED`] from that poll on.
    pub(super) fn aged(&self) -> bool {
        self.aged.get()
    }

    /// Counts one poll and sets the clock of `storage`, the tenure's storage, to the count's reading ([`tick`]). The poll whose reading is the last one the clock gives latches the stop, in that poll and whoever reads the clock behind it.
    pub(super) fn poll(&self, storage: &Storage<TestPlatform>) {
        let polls = self.polls.get().saturating_add(1);
        self.polls.set(polls);
        if !tick(storage, polls, self.polls_a_ns.get()) {
            self.aged.set(true);
        }
    }

    /// Sets the count to `polls` at `polls_a_ns` polls a nanosecond, and the clock of `storage` to that count's reading, as a poll that counted up to it would. It is the cases' own call: a case brings a tenure near the last reading of its clock by it, with no poll taken for each nanosecond, and holds a tenure to another number of polls a nanosecond than the module's.
    pub(super) fn set(&self, storage: &Storage<TestPlatform>, polls: u64, polls_a_ns: u64) {
        self.polls.set(polls);
        self.polls_a_ns.set(polls_a_ns);
        self.aged.set(!tick(storage, polls, polls_a_ns));
    }
}

/// The state of `log` beside its reading where it is open, for a caller that holds the capture mutex: one take of the mutex reads both.
fn read(log: &SuffixLog) -> (Journal, Option<Logged>) {
    let start = log.recorded().start;
    // The log keeps its tenure's pair from its opening on, through a close.
    match (log.is_open(), log.tenure().is_some()) {
        (true, _) => {
            let read = Logged {
                records: log.next_seq(),
                sealed: log.head() - start,
                written: log.durable() - start,
            };
            (Journal::Open, Some(read))
        }
        (false, true) => (Journal::Closed, None),
        (false, false) => (Journal::Unopened, None),
    }
}

/// What refuses an open over a [`Holder`] that holds a storage.
const FILLED: &str = "storage: the holder holds a storage";

/// The one-use holder of a tenure's storage. Its caller makes it empty, one [`open`] fills it with the storage that open builds from its plan, and the tenure borrows the storage from it, so the holder outlives the tenure. No other code fills it, and it hands its storage to no caller: a storage reaches an open by no way but that open's own build from its own plan, and between that build and the attach no code of the open's caller holds a path to it, the gate, the rig's draw of a session and a driver's watch among them. A caller reads the storage of a tenure that opened through the tenure's volume.
#[derive(Default)]
pub(crate) struct Holder {
    storage: OnceCell<Storage<TestPlatform>>,
}

impl Holder {
    /// Whether an open built a storage into the holder. A holder that an open was refused over ahead of that step, or over a plan whose storage was refused, stays empty; a filled holder stays filled, whatever became of its open and its tenure.
    pub(crate) fn filled(&self) -> bool {
        self.storage.get().is_some()
    }

    /// Builds the storage of `plan` into the empty holder and returns it. The holder is read ahead of the build, and nothing fills it between that reading and the fill: it is shared with no other thread, and the build reaches no holder.
    ///
    /// # Errors
    ///
    /// [`FILLED`] for a holder that holds a storage, with no storage built, or `shape` with the plan's refusal of its storage, which leaves the holder empty.
    fn fill(&self, plan: &Planned) -> Result<&Storage<TestPlatform>, Cut> {
        if self.filled() {
            return Err(Cut::new(FILLED));
        }
        let built = plan.storage();
        let storage = built.map_err(|why| Cut::new(format!("shape {why}")))?;
        Ok(self.storage.get_or_init(|| storage))
    }
}

/// One open tenure of the module over a rig's volume: live behind a cold open, with its suffix log open once [`Tenure::log`] returned `Ok`.
///
/// The tenure's store is a simulated store that holds one shard, the tenure's shard record with that record's empty coverage pages, seeded at the volume's session. It lives for the log's opening: the tenure keeps the record the store committed last.
pub(crate) struct Tenure<'s, 'a, D: Disk> {
    pub(super) volume: RigVolume<'s, 'a, D>,
    layout: Layout,
    /// The bounds of the plan the tenure opened under: the log opens under them, and the check behind a run steps for the blocks they let the log hold unwritten.
    bounds: SuffixBounds,
    /// The classes of the plan's shape, in the shape's order: a request of the tenure's operations names a class by its place here.
    classes: Vec<Class>,
    record: Option<ShardRecord>,
    /// The tenure's one possibly-named set, kept once the opening of the log returned `Ok`: the set that the first Publish settled, with that checkpoint's slot named. A pass over the tenure stages its units through it.
    set: Option<PossiblyNamed>,
    /// A stage of the checkpoint that the first Publish named, kept beside the set with its units: the twin of the published stage that [`published`] encodes and holds to that stage's first unit ahead of the Publish. The check behind a run reads the first unit back through it.
    first: Option<StagedCheckpoint>,
    /// The tenure's clock: the count of polls that sets it.
    clock: Clock,
    /// What the wait of the tenure's opening took.
    opening: Opening,
    dir: PathBuf,
    /// The owner lock the open was handed, borrowed for as long as the tenure lives: under it `dir` leads through the lock's descriptor.
    _lock: Option<&'s OwnerLock>,
}

impl<'s, 'a, D: Disk> Tenure<'s, 'a, D> {
    /// The shard record the tenure's store committed last, `None` until the log's opening seeded the store. Behind an opening that returned `Ok` it names the first checkpoint and the tenure's suffix.
    pub(crate) fn record(&self) -> Option<&ShardRecord> {
        self.record.as_ref()
    }

    /// The tenure's state directory in the form its open admitted: under an owner lock the held form, and else the name the open was given. The held form leads to the directory that lock holds while the lock lives, and on a thread that holds the lock's descriptor at its number; the tenure borrows the lock, so the lock outlives the tenure. Where the cell's binding file stands in its start form the held form is the lock's state path, a name. A read or a write of the tenure's state goes by this path.
    pub(crate) fn dir(&self) -> &Path {
        &self.dir
    }

    /// The owner lock the open was handed, as the tenure borrows it for as long as it lives.
    #[cfg(test)]
    pub(super) fn lock(&self) -> Option<&'s OwnerLock> {
        self._lock
    }

    /// The tenure's volume beside the classes of its plan's shape in the shape's order, for the operations over the tenure.
    pub(super) fn parts(&mut self) -> (&mut RigVolume<'s, 'a, D>, &[Class]) {
        (&mut self.volume, &self.classes)
    }

    /// The tenure's volume beside its one possibly-named set and its clock, for a capture pass over the tenure; `None` ahead of the log's opening and behind an opening that did not return `Ok`.
    pub(crate) fn pass_parts(
        &mut self,
    ) -> Option<(&mut RigVolume<'s, 'a, D>, &mut PossiblyNamed, &Clock)> {
        let set = self.set.as_mut()?;
        Some((&mut self.volume, set, &self.clock))
    }

    /// What the wait of the tenure's opening took, from the attach to the volume's reading live.
    pub(crate) fn opening(&self) -> Opening {
        self.opening
    }
}

/// The bound of a tenure's opening on a rig whose patience is a time: the attach, the format's survey of the plan's delta region and the replay behind it, as one wait. The format's bootstrap surveys the whole delta region of the layout its attach bound ahead of its first root write, and once more behind a survey that marked no unit, each run of it read through a maintenance buffer. A plan of this module holds a journal block for the records of every key its run fills: at the sizes of the workload, 636,000 records of 161 bytes, that is 25,000 blocks at the least, where the cell's layout holds 33 (`layout_tests`). Those reads, one run behind the other, pass the 10 seconds that the volume's rig gives each other step at well under a millisecond a read, on a sound volume. So the opening alone waits 180 seconds, and each other wait of the module keeps the rig's own patience. The longer bound is not what ends a command that a device holds: the driver reports such a command by the I/O timeout of its connection, which this bound leaves as it stands.
pub(super) const OPENING: Duration = Duration::from_secs(180);

/// The patience of a tenure's opening on a rig whose own patience is `own`: [`OPENING`] where that patience is a time, and where it counts polls as many times that count as [`OPENING`] is of [`PATIENCE`], the time the volume's rig waits at each other step.
fn opening(own: Patience) -> Patience {
    let times = (OPENING.as_secs() / PATIENCE.as_secs().max(1)) as usize;
    match own {
        Patience::Wall(_) => Patience::Wall(OPENING),
        Patience::Polls(most) => Patience::Polls(most.saturating_mul(times)),
    }
}

/// What the wait of a tenure's opening took: the turns of the wait, each of one poll of the rig at the most, and the microseconds of the machine's clock from the wait's start to its end. A run states both, so that a run on a volume shows how far its opening stood from [`OPENING`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Opening {
    pub(crate) polls: u64,
    pub(crate) us: u64,
}

/// Makes `attempt` until it returns a value, under `patience`: the value, or `None` where the patience ended the wait, with what the wait took.
fn waited_by<T>(
    patience: Patience,
    mut attempt: impl FnMut() -> Option<T>,
) -> (Option<T>, Opening) {
    let (started, mut polls) = (Instant::now(), 0);
    let took = |polls: usize| Opening {
        polls: polls as u64,
        us: u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX),
    };
    while patience.allows(polls, started.elapsed()) {
        if let Some(done) = attempt() {
            return (Some(done), took(polls));
        }
        polls += 1;
    }
    (None, took(polls))
}

fn waited<'a, R: Rig<'a>, T>(attempt: impl FnMut() -> Option<T>) -> Option<T> {
    waited_by(R::PATIENCE, attempt).0
}

fn label(outcome: &MetadataOutcome) -> String {
    format!("{:?}", crate::failover::report::Metadata::from(outcome))
}

/// `shut` ends a tenure's volume: it closes the volume and stops its driver. The close ends the volume's journal writer: the volume submits no block behind it, so a sealed block still queued and the records of the log's open block stay off the medium. A block write the device holds at the close may land, and the log keeps reading it unwritten. A close or a release that does not end leaves the volume with the rig, and the cut reads unproven. The shut reads nothing of a run: behind a run that returned `Ok`, [`Tenure::whole`] is the check ahead of it. `rig` is the rig the tenure opened over, as [`open`] states.
pub(super) fn shut<'a, R: CellRig<'a>>(
    rig: &mut R,
    mut volume: RigVolume<'_, 'a, R::Disk>,
) -> Result<(), Cut> {
    let mut out = Vec::with_capacity(EVENTS);
    let quiesced = waited::<R, _>(|| match volume.close() {
        QuiesceProgress::Quiesced(_) => Some(()),
        _ => {
            idle(rig, &mut volume, &mut out);
            None
        }
    });
    if quiesced.is_none() {
        let progress = volume.close();
        if !matches!(progress, QuiesceProgress::Quiesced(_)) {
            rig.contain(volume);
            return Err(Cut::unproven(format!("close {progress:?}")));
        }
    }
    match volume.release_driver() {
        Ok((_, disk)) => rig.stop_driver(disk),
        Err(held) => {
            let what = format!("release-driver {:?}", held.1);
            rig.contain(held);
            Err(Cut::unproven(what))
        }
    }
}

enum Replayed {
    Live,
    Refused(String),
    Terminal(String),
}

/// `stepped` advances the replay within the current sample. `None` tells the caller that the replay needs another sample.
fn stepped<'a, R: CellRig<'a>>(
    rig: &mut R,
    volume: &mut RigVolume<'_, 'a, R::Disk>,
) -> Option<Replayed> {
    if let Some(failure) = rig.read_failure() {
        return Some(Replayed::Terminal(failure));
    }
    let refused = || Some(Replayed::Refused("Replay".to_owned()));
    match volume.readiness() {
        Readiness::Live => Some(Replayed::Live),
        Readiness::Loaded => match begin_replay(volume, rig.records()) {
            Err(failure) => Some(Replayed::Terminal(format!("{failure:?}"))),
            Ok(Some(true)) => stepped(rig, volume),
            Ok(Some(false)) => refused(),
            Ok(None) => None,
        },
        Readiness::Replaying if window_open(volume) => match volume.complete_replay() {
            Ok(Readiness::Live) => Some(Replayed::Live),
            _ => refused(),
        },
        Readiness::Replaying => None,
        _ => refused(),
    }
}

/// Each turn of the open's wait allows at most one poll, a caller's poll that `polled` reports among them. `replayed` checks the replay behind the poll, so the last allowed poll can decide the open.
fn replayed<'a, R: CellRig<'a>>(
    rig: &mut R,
    volume: &mut RigVolume<'_, 'a, R::Disk>,
    out: &mut Vec<ReadEvent<'a>>,
    polled: bool,
) -> Option<Replayed> {
    let ahead = stepped(rig, volume);
    if ahead.is_some() || polled {
        return ahead;
    }
    idle(rig, volume, out);
    stepped(rig, volume)
}

/// Attaches `storage`'s volume under `authority`, formats it where it holds no format, and waits for it to read live, under the opening's own patience ([`opening`]) and not the rig's. On a refusal `code` names it, and where the refused volume's shut fails `stop` names the failed step. Beside the volume it returns what the wait took.
fn cold<'s, 'a, R: CellRig<'a>>(
    rig: &mut R,
    storage: &'s Storage<TestPlatform>,
    authority: ServingAuthority,
) -> Result<(RigVolume<'s, 'a, R::Disk>, Opening), Refused> {
    let mut volume = rig.try_attach(storage, authority)?;
    let mut out = Vec::with_capacity(EVENTS);
    let (opened, took) = waited_by(opening(R::PATIENCE), || {
        if let Some(failure) = rig.read_failure() {
            return Some(Err(failure));
        }
        if volume.metadata_outcome() == MetadataOutcome::Unformatted
            && let Err(failure) = format(&mut volume, rig.records())
        {
            return Some(Err(match failure {
                crate::soak::SoakFailure::Metadata { outcome } => label(&outcome),
                failure => format!("{failure:?}"),
            }));
        }
        let polled = matches!(
            volume.metadata_outcome(),
            MetadataOutcome::Bootstrapping | MetadataOutcome::Unformatted
        );
        if polled {
            idle(rig, &mut volume, &mut out);
        }
        match volume.metadata_outcome() {
            MetadataOutcome::Open => {
                replayed(rig, &mut volume, &mut out, polled).map(|replayed| match replayed {
                    Replayed::Live => Ok(()),
                    Replayed::Refused(code) | Replayed::Terminal(code) => Err(code),
                })
            }
            MetadataOutcome::Bootstrapping | MetadataOutcome::Unformatted => None,
            outcome => Some(Err(label(&outcome))),
        }
    });
    if let Some(failure) = rig.read_failure() {
        return Err(Refused::new(failure).behind(shut(rig, volume)));
    }
    let refusal = match opened {
        Some(Ok(())) => return Ok((volume, took)),
        Some(Err(code)) => code,
        None if volume.metadata_outcome() == MetadataOutcome::Open => "Replay".to_owned(),
        None => "Bootstrapping".to_owned(),
    };
    Err(Refused::new(refusal).behind(shut(rig, volume)))
}

/// Zeroes the medium for a tenure of `plan`, in the state directory `dir`: the cell's zeroing of the plan's shape, with every guard and every step of it, and behind it the rest of the plan's prefix. The cell zeroes the prefix of its own layout of the shape, which holds the roots, the checkpoint slots and the journal blocks of the cell's count, removes the owner file ahead of its first write and the soak store behind its last. A plan of more journal blocks than that count lies past the cell's prefix, and a tenure that sealed a block there leaves it on the medium: a later tenure on that medium, cold and of a session at or below that block's, would find the block in its format's survey and wait in its bootstrap. So the bytes from the cell's prefix to the plan's are zeroed here, by the write loop of the cell's zeroing over a driver of its own, behind the cell's zeroing and its guards: the driver's capacity, its command table's depth and the metadata area of the plan's units are held again for that driver. A plan whose prefix is the cell's or lies below it writes nothing more.
///
/// # Errors
///
/// The cut of the cell's zeroing; `bytes: the plan's prefix` for a plan whose prefix passes `u64`; behind the cell's zeroing the cut of `admit`, the rig's refusal of a driver, `capacity N` for a driver of another capacity than the shape's, `table`, `profile` or `area` with the refusal, and `zero N` with the offset and the cause of a write that was refused, failed or did not end, each behind the stop of the driver; a table that does not come idle is left with the rig and the cut reads unproven.
pub(crate) fn zero<'a, R: CellRig<'a>>(
    rig: &mut R,
    dir: &Path,
    plan: &Planned,
    admit: &mut dyn FnMut() -> Result<(), Cut>,
) -> Result<(), Cut> {
    let from = plan.shape.prefix().map_err(Cut::new)?;
    let end = plan.layout.units.checked_mul(IO_UNIT as u64);
    let end = end.ok_or_else(|| Cut::new("bytes: the plan's prefix"))?;
    zero_shape(rig, dir, &plan.shape, admit)?;
    if end <= from {
        return Ok(());
    }
    admit()?;
    let disk = rig.driver().map_err(Cut::from)?;
    let capacity = disk.geometry().capacity;
    let depth = plan.shape.values().table_depth;
    let held = if capacity != plan.shape.bytes {
        Err(format!("capacity {capacity}"))
    } else if let Err(error) = CommandTable::check_driver(&disk, depth) {
        Err(format!("table {error:?}"))
    } else {
        let facts = disk
            .attach_facts()
            .ok_or("profile NoAttachFacts".to_owned());
        facts.and_then(|facts| {
            let profile = PersistenceProfile::derive(facts);
            let profile = profile.map_err(|refusal| format!("profile {refusal:?}"))?;
            let area = area(profile, plan.layout.units, facts);
            area.map(drop)
                .map_err(|refusal| format!("area {refusal:?}"))
        })
    };
    if let Err(refusal) = held {
        return Err(Cut::new(refusal).behind(rig.stop_driver(disk)));
    }
    let arena = rig.arena();
    let mut table = match CommandTable::new(disk, arena, 4, &mut EngineBudget::new(usize::MAX)) {
        Ok(table) => table,
        Err((error, disk)) => {
            return Err(Cut::new(format!("table {error:?}")).behind(rig.stop_driver(disk)));
        }
    };
    let pool = arena.report(PoolKind::ReceiveWrite).buffer_len;
    let span = u64::from(table.geometry().max_transfer().min(pool));
    let (mut at, mut out) = (from, Vec::with_capacity(4));
    let mut fault = (span == 0).then(|| Cut::new("zero span"));
    while at < end && fault.is_none() {
        let len = span.min(end - at);
        let staged = (arena.acquire(PoolKind::ReceiveWrite))
            .map_err(|error| format!("buffer {error:?}"))
            .and_then(|mut buffer| {
                let range = DeviceRange::new(at, len as u32).map_err(|error| variant(&error))?;
                buffer.bytes_mut()[..len as usize].fill(0);
                Ok((buffer, range))
            });
        let written = staged.and_then(|(buffer, range)| {
            // A refusal ends the writes and stops the driver.
            admit().map_err(|cut| cut.what)?;
            (table.submit_write(buffer, range))
                .map_err(|rejected| format!("refused {:?}", rejected.refusal))?;
            let done = waited::<R, _>(|| {
                rig.service();
                table.poll(&mut out);
                out.pop()
            });
            match done {
                Some(Terminal::Written { .. }) => Ok(()),
                Some(Terminal::Failed {
                    failure, status, ..
                }) => Err(format!("failed {failure:?} {status:?}")),
                Some(other) => Err(variant(&other)),
                None => Err("unfinished".to_owned()),
            }
        });
        match written {
            Ok(()) => at += len,
            Err(cause) => fault = Some(Cut::new(format!("zero {at} {cause}"))),
        }
    }
    let stopped = match table.release_idle() {
        Ok(disk) => rig.stop_driver(disk),
        Err(mut table) => {
            let mut progress = "idle".to_owned();
            let quiet = waited::<R, _>(|| {
                rig.service();
                out.clear();
                let read = table.quiesce(&mut out);
                progress = format!("{read:?}");
                matches!(read, QuiesceProgress::Quiesced(_)).then_some(())
            });
            out.clear();
            let released = match quiet {
                Some(()) => table.release_idle(),
                None => Err(table),
            };
            match released {
                Ok(disk) => rig.stop_driver(disk),
                Err(table) => {
                    rig.contain(table);
                    Err(Cut::unproven(format!("zero table {progress}")))
                }
            }
        }
    };
    match fault {
        Some(fault) => Err(fault.behind(stopped)),
        None => stopped,
    }
}

/// Opens a tenure of `plan` cold over `rig`'s volume, with no log open, and returns the session the open drew beside the tenure or what refused it; the session is `None` where the open was refused ahead of the draw. The steps are those the cell's open takes with no owner file standing, in their order: the state directory `dir` is checked against the device's directory and the capacity against the shape, the storage of `plan` is built into `holder`, as the cell builds its storage from the shape into its caller's holder, `admit` is read once ahead of the session's draw, the owner file of `dir` and its authorization are retired, and the volume is attached, formatted and brought live. A standing owner file is retired unread.
///
/// `holder` is its caller's and empty, and one open fills it: an open over a holder that holds a storage is refused ahead of the build, of the gate and of the draw, whatever that storage is, so a second open over the holder of a live tenure, of a shut one or of an open that was refused behind its build ends there. The tenure borrows the storage from the holder, so the holder outlives it, and keeps the plan's bounds and the ordered classes of its shape. The holder hands its storage to no caller: the gate, the rig's draw and a driver's watch read whether it is filled ([`Holder::filled`]) and nothing more, so no code of the open's caller closes, withdraws or attaches the storage between its build and the attach, and the open reads it nowhere between them. A caller reads the storage of a tenure that opened through the tenure's volume. The attach behind the retirement hands the storage to the rig, whose attach makes the product's own checks: it can still refuse, and a refusal there returns behind the session's draw and both retirements.
///
/// `rig` drives no other live tenure. The open does not read whether it does, and neither the holder nor the owner lock's borrow holds a rig to one tenure: a caller opens a second tenure over a rig only once the first one's shut returned `Ok`, also with an empty holder. Every later call over the tenure (the log's opening, the operations, the check behind a run and the shut) takes the rig the tenure opened over, or an adapter over that rig as the cases' steered rig is, and no other rig of its type.
///
/// A caller that holds the owner lock of `dir` hands it as `lock`, and the tenure borrows it for as long as it lives. The open then admits `dir` in the held form ahead of the overlap check, by the io2 case's [`held_form`]: the cell's admission for the lock, a name that still leads to the directory the lock holds, the owner and the mode read through the path the lock holds, and a path through the lock's own descriptor. That check and the owner file's retirement act in the directory the lock holds: a directory that takes `dir`'s name behind the admission keeps its owner file. The path leads to that directory while the lock lives, and on a thread that holds the lock's descriptor at its number. With no lock every step goes by `dir`'s name, for a rig whose state directory no other process reaches.
///
/// # Errors
///
/// Ahead of the session's draw, in this order: `state-directory` for a `dir` that is no absolute path, under `lock` the cut of [`held_form`], which is the cell's refusal of a `dir` that `lock` does not hold or of a held directory that is not private to this user, or a lookup of the name or of the held path that failed, the rig's refusal of its device directory, `state-directory` for a `dir` that is not apart from that directory, `shape capacity N` for a rig whose capacity `N` is not the shape's, `storage: the holder holds a storage` for a `holder` that holds one, `shape` with the plan's refusal of its storage, the cut of `admit`, and the rig's refusal of an authority. Behind the draw: `owner-file` with the kind of the error that the retirement of the authorization or of the owner file returned, or the refusal's code with its reason and the failed step of the refused volume's shut.
///
/// # Panics
///
/// For a plan of a shape with no CPU pair, where the read of the calling thread's affinity fails at the storage's build into the holder, as [`Planned::storage`] states: ahead of the gate and the session's draw, with the holder left empty and neither file retired. The build is reached only behind the refusals that stand ahead of it, a filled holder among them. A plan of a shape that states its pair makes no such read in its build; what the rig and the gate call is theirs.
pub(crate) fn open<'s, 'a, R: CellRig<'a>>(
    rig: &mut R,
    lock: Option<&'s OwnerLock>,
    dir: &Path,
    plan: &Planned,
    holder: &'s Holder,
    admit: &mut dyn FnMut() -> Result<(), Cut>,
) -> (Option<u64>, Result<Tenure<'s, 'a, R::Disk>, Cut>) {
    let mut session = None;
    let opened = (|| {
        if !dir.is_absolute() {
            return Err(Cut::new("state-directory"));
        }
        let dir = lock.map_or_else(|| Ok(dir.to_owned()), |lock| held_form(lock, dir))?;
        let admitted = rig.device_dir().map_err(Cut::from)?;
        let (device, held) = tenure_form::device_parts(admitted);
        if overlap(&dir, device) != Overlap::Apart {
            return Err(Cut::new("state-directory"));
        }
        let cap = rig.cap();
        if cap != plan.shape.bytes {
            return Err(Cut::new(format!("shape capacity {cap}")));
        }
        let storage = holder.fill(plan)?;
        admit()?;
        let authority = rig.authority().map_err(Cut::from)?;
        session = Some(authority.session().get());
        tenure_form::revoked(&held, rig.serial())
            .and_then(|()| state::retire(&dir, state::OWNER))
            .map_err(|error| Cut::new(format!("owner-file {:?}", error.kind())))?;
        // The cold tenure writes its checkpoint under the plan's layout, which its attach binds.
        let authority = tenure_form::cold_authority(authority, plan.layout);
        let (volume, opening) = cold(rig, storage, authority).map_err(Cut::from)?;
        Ok(Tenure {
            volume,
            layout: plan.layout,
            bounds: plan.bounds,
            classes: plan.shape.classes.clone(),
            record: None,
            set: None,
            first: None,
            clock: Clock::new(),
            opening,
            dir,
            _lock: lock,
        })
    })();
    (session, opened)
}

type Staging = Result<Result<(), UnitRefused>, CaptureError>;

/// The rig's read failure in the words of a cut, where the rig latched one.
fn misread<'a, R: Rig<'a>>(rig: &R) -> Option<String> {
    let failure = rig.read_failure()?;
    Some(format!("read-step {failure}"))
}

/// One step of `rig` over `volume` with its events dropped, as the cell's `idle` takes one over a rig of the cell.
fn poll<'a, R: Rig<'a>>(
    rig: &mut R,
    volume: &mut RigVolume<'_, 'a, R::Disk>,
    out: &mut Vec<ReadEvent<'a>>,
) {
    rig.step(volume, out);
    out.clear();
}

/// Whether `volume` admits no unit command again: it is lost or closed, its readiness stopped its metadata work, or its metadata's outcome is no longer `Open`. Each of the four holds for the rest of the volume's attach, so a unit command the volume refuses for one of them is refused at every later step. `is_lost` asks the driver, so a loss that the driver latched while idle reads as lost here.
pub(super) fn spent<D: Disk>(volume: &RigVolume<'_, '_, D>) -> bool {
    volume.is_lost()
        || volume.is_closed()
        || volume.readiness().stops_metadata()
        || volume.metadata_outcome() != MetadataOutcome::Open
}

/// What ends a unit command over a volume that [`spent`] reads.
pub(super) const SPENT: &str = "the volume admits no unit command";

/// Runs one unit command of a stage to its end: `stage` stages it, and the rig is stepped until the volume reports the command's end. A busy journal cell, a missing buffer, a command the volume does not admit now and a held capture mutex leave the command for the next step. A volume that admits no unit command again, as [`spent`] reads it, ends a command that is not yet staged with [`SPENT`], ahead of its stage and with no step more; a command that is staged is stepped to its end. A read failure of the rig ends the wait with that failure, ahead of that reading and ahead of an end that the same poll delivered. The wait's return shows no end of the command at the device: a command that is staged or that the device still holds is left to the caller's shut. A wait that the rig's patience ends with no end delivered reads `unfinished`.
fn commanded<'s, 'a, R: Rig<'a>>(
    rig: &mut R,
    volume: &mut RigVolume<'s, 'a, R::Disk>,
    staged: &mut StagedCheckpoint,
    mut stage: impl FnMut(&mut RigVolume<'s, 'a, R::Disk>, &mut StagedCheckpoint) -> Staging,
) -> Result<UnitDone, String> {
    use UnitRefused::{Buffer, Busy, Unadmitted};
    let (mut out, mut unstaged) = (Vec::with_capacity(EVENTS), true);
    let ended = waited::<R, _>(|| {
        if let Some(failure) = misread(rig) {
            return Some(Err(failure));
        }
        if unstaged {
            if spent(volume) {
                return Some(Err(SPENT.to_owned()));
            }
            match stage(volume, staged) {
                Ok(Ok(())) => unstaged = false,
                Ok(Err(Busy | Buffer | Unadmitted)) | Err(CaptureError::Unavailable) => {}
                Ok(Err(refused)) => return Some(Err(variant(&refused))),
                Err(error) => return Some(Err(variant(&error))),
            }
        }
        poll(rig, volume, &mut out);
        match unstaged {
            true => None,
            false => volume.take_unit_for(staged).map(Ok),
        }
    });
    match misread(rig) {
        Some(failure) => Err(failure),
        None => ended.unwrap_or_else(|| Err("unfinished".to_owned())),
    }
}

/// The tenure's store while its log opens: the client of a simulated store that holds one shard, the tenure's shard record with that record's empty coverage pages, the slots that record may name, the read the store committed last, and the record's generation, owner and attempts.
struct Store {
    client: Client<Shared, MemLog>,
    possible: PossiblyNamed,
    read: Read<ShardRecord>,
    own: Target,
}

impl Store {
    /// A store seeded with the shard record of `session`, which names the session's active volume, no spare and no checkpoint, and the set of `layout`'s slots with none named.
    fn seeded(session: &Session, layout: Layout) -> Result<Self, Cut> {
        let own = session.target();
        let seed = ShardRecord {
            shard: session.shard(),
            generation: own.generation,
            owner: own.owner,
            attempts: own.attempts,
            active: session.active(),
            spare: None,
            ..record()
        };
        let client = Client::open(Shared::new(), MemLog::default());
        let mut client = client.map_err(|error| Cut::new(format!("store {:?}", error.kind())))?;
        let read = client.create_shard(seed);
        Ok(Self {
            read: read.map_err(|error| Cut::new(format!("store {error:?}")))?,
            possible: PossiblyNamed::new((seed.shard, session.get()), layout, None),
            client,
            own,
        })
    }
}

/// The policy of the log's first pass, with a pass due: it admits the layout's entries over the pool's slots, and its intervals are the least a policy takes, since the pass runs with no operation in flight.
///
/// # Errors
///
/// `TornDown` for a storage that is no longer live, or `capture-policy` with the policy's refusal.
pub(super) fn first_pass(
    storage: &Storage<TestPlatform>,
    layout: Layout,
) -> Result<CapturePolicy, Cut> {
    let members = layout.entries as usize;
    let pool = storage.live_pool().ok_or_else(|| Cut::new("TornDown"))?;
    let config = CaptureConfig {
        n_max: members,
        slot_bound: pool.records().len(),
        byte_trigger: 1,
        time_ceiling_ns: u64::MAX,
        paced_unit_ns: 1,
        fast_unit_ns: 1,
        decision_ns: 1,
        max_removals_per_second: 1,
        q_cap: members,
        extent_words: members,
    };
    let policy = CapturePolicy::new(config, 0, &mut EngineBudget::new(usize::MAX));
    let mut policy = policy.map_err(|error| Cut::new(format!("capture-policy {error:?}")))?;
    policy.changed_bytes(u64::MAX);
    Ok(policy)
}

/// Walks pass `counter` over the membership of `volume`'s storage, stages its checkpoint in a free slot of `store`'s set, writes each unit and reads it back behind a reading of `admit`, proves the cut intact and publishes the checkpoint. A read-back that ends with other bytes than the unit's ends the walk at that unit with `read back other bytes`: the Publish refuses such a stage itself, but only behind the cut's proof, which leaves the suffix required. A read-back whose end arrives over a volume that admits no unit command again ([`spent`]) ends the walk there with [`SPENT`], so the proof and the Publish follow a last read-back over a volume that still admits one. Behind `Ok`, `store.read` is the record that names it.
///
/// The Publish takes the units of the stage it names, and a read-back through a stage that holds no unit compares nothing. So the walk encodes the cut a second time, over a set of its own that no store reads, into a twin of the stage, and holds the twin to the stage ahead of the first unit write: the same slot, and a first unit of the same bytes. The twin is never written and never published, so it keeps its units, and it is what the walk returns behind `Ok`: a read-back through it compares the bytes a read returns with the bytes of unit 0 as they stood ahead of the Publish.
fn published<'a, R: CellRig<'a>>(
    rig: &mut R,
    volume: &mut RigVolume<'_, 'a, R::Disk>,
    store: &mut Store,
    counter: u32,
    admit: &mut dyn FnMut() -> Result<(), Cut>,
) -> Result<StagedCheckpoint, Cut> {
    let storage = volume.storage();
    let tenure = (volume.tenure().shard(), volume.session());
    let capture = |error: CaptureError| Cut::new(format!("capture {error:?}"));
    let slots = storage.pool().records().len();
    let mut entries: Vec<CaptureEntry> = Vec::new();
    let mut copy = |entry: &CaptureEntry| entries.push(entry.clone());
    while (storage.capture_visit(counter, slots, &mut copy)).map_err(capture)? > 0 {}
    entries.extend(storage.capture_saved(counter).map_err(capture)?);
    let checkpoint = Checkpoint {
        shard: tenure.0,
        session: tenure.1,
        capture: counter,
    };
    let seal = seal(storage).ok_or_else(|| Cut::new("checkpoint block-write"))?;
    let cut = (checkpoint, entries.as_slice());
    let budget = EngineBudget::unlimited();
    let mut staged = StagedCheckpoint::new(seal, &mut store.possible, cut, &budget)
        .map_err(|error| Cut::new(format!("checkpoint {error:?}")))?;
    let mut apart = PossiblyNamed::new(tenure, *store.possible.layout(), None);
    let kept = StagedCheckpoint::new(seal, &mut apart, cut, &budget)
        .map_err(|error| Cut::new(format!("checkpoint {error:?}")))?;
    let (twin, own) = (kept.units().first(), staged.units().first());
    if kept.slot() != staged.slot() || twin.is_none() || twin != own {
        return Err(Cut::new("checkpoint: the kept stage is not the staged one"));
    }
    for at in 0..staged.units().len() as u32 {
        admit()?;
        let unit = |step: &str, done: Result<UnitDone, String>| {
            let done = done.map_or_else(|why| why, |done| format!("{done:?}"));
            Cut::new(format!("checkpoint-unit {at}: {step} {done}"))
        };
        let set = &store.possible;
        let written = commanded(rig, volume, &mut staged, |volume, staged| {
            storage.submit_capture_unit(counter, || volume.stage_unit_write(set, staged, at))
        });
        if !matches!(written, Ok(UnitDone::Written { .. })) {
            return Err(unit("write", written));
        }
        let slot = staged.slot();
        let read = commanded(rig, volume, &mut staged, |volume, _| {
            Ok(volume.stage_unit_read(set, (slot, at)))
        });
        if !matches!(read, Ok(UnitDone::Read { .. })) {
            return Err(unit("read", read));
        }
        if !staged.unit_verified(at) {
            return Err(unit("read back", Err("other bytes".to_owned())));
        }
        if spent(volume) {
            return Err(unit("read", Err(SPENT.to_owned())));
        }
    }
    let proof = storage.cut_intact(tenure, counter).map_err(capture)?;
    let pass = (&proof, storage.capture_epoch());
    let held = (store.own, None);
    let committed = publish(
        &mut store.client,
        &mut store.possible,
        &store.read,
        held,
        pass,
        &mut staged,
    );
    store.read = committed.map_err(|refused| Cut::new(format!("publish {refused:?}")))?;
    Ok(kept)
}

impl<'s, 'a, D: Disk> Tenure<'s, 'a, D> {
    /// Opens the tenure's suffix log under the bounds of the plan the tenure opened under, once. `rig` is the rig the tenure opened over, or an adapter over it, as [`open`] states. A simulated store is seeded with the shard record of the volume's session. Behind a reading of `admit`, one capture pass is started by the storage's own call, its checkpoint of the tenure's membership is written, read back and published to the store, and the pass's end is asked once by the storage's own call, whatever its publication returned: a capture mutex that another holds at that call leaves the pass in flight. The suffix then opens over the record that names that checkpoint.
    ///
    /// # Errors
    ///
    /// The cut of `admit`, the step that refused, `suffix: the log reads not open` where the log did not open: with the suffix recorded in the store where the opening reached its reservation, as under a plan's bounds that admit no block, and with a record that names the checkpoint alone where the placement's one try of the capture mutex did not take it ([`Tenure::record`] reads which), or `suffix: opened before` on a call behind one that seeded the store. Where the publication returned a cut, that cut is returned and the result of the pass's end is dropped. The tenure stays attached at every return, for its caller to shut, and its log opens only in a call that returns `Ok`. A refusal behind the cut's proof leaves the suffix required and not open, so every later fill is refused.
    pub(crate) fn log<R: CellRig<'a, Disk = D>>(
        &mut self,
        rig: &mut R,
        admit: &mut dyn FnMut() -> Result<(), Cut>,
    ) -> Result<(), Cut> {
        if self.record.is_some() {
            return Err(Cut::new("suffix: opened before"));
        }
        let bounds = self.bounds;
        let storage = self.volume.storage();
        let mut store = Store::seeded(self.volume.tenure(), self.layout)?;
        self.record = Some(*store.read.value());
        admit()?;
        let mut policy = first_pass(storage, self.layout)?;
        let free = store.possible.free_slot().is_some();
        let counter = match storage.try_start_capture(&mut policy, 0, false, false, free) {
            Ok(Some(started)) => started.counter,
            Ok(None) => return Err(Cut::new("capture-start: no pass is due")),
            Err(error) => return Err(Cut::new(format!("capture-start {error:?}"))),
        };
        let checkpointed = published(rig, &mut self.volume, &mut store, counter, admit);
        self.record = Some(*store.read.value());
        let finished = storage.finish_capture(&mut policy, counter);
        let staged = checkpointed?;
        finished.map_err(|error| Cut::new(format!("capture-finish {error:?}")))?;
        let (set, held) = (&mut store.possible, (store.read, store.own));
        let opened = tenure_form::suffix_opened(&mut store.client, set, held, storage, bounds);
        let (read, opened) = opened.map_err(|refused| Cut::new(format!("suffix {refused:?}")))?;
        self.record = Some(*read.value());
        // The tenure's store takes no step behind the opening, so the volume counts every durable block of the
        // log as certified: a replaced slot returns once the block of its record is written.
        tenure_form::certified(&mut self.volume);
        if opened {
            self.set = Some(store.possible);
            self.first = Some(staged);
        }
        match opened {
            true => Ok(()),
            false => Err(Cut::new("suffix: the log reads not open")),
        }
    }
}

/// The polls that the frame's check behind a run counted in the tenure's clock: those of its drain, which steps the tenure until each block the log sealed reads written, and those of its one read of the volume behind that drain. Both are 0 for a tenure whose run was not called or returned a cut, which the frame does not check.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct CheckPolls {
    pub(crate) drain: u64,
    pub(crate) read: u64,
}

/// What a tenure left: the session its open drew, the value of its run where the frame kept it, the step that ended it early, and the polls that the check behind the run counted in the tenure's clock. `ran` holds the value of a run that returned `Ok` over a volume the frame's check read whole, also where the shut behind it failed and `cut` holds that shut's cut. It is `None` where the run was not called, where the run returned a cut, and where the frame's check behind the run cut the tenure: the frame drops the value of such a run.
#[derive(Debug)]
pub(crate) struct Ended<T> {
    pub(crate) session: Option<u64>,
    pub(crate) ran: Option<T>,
    pub(crate) cut: Option<Cut>,
    pub(crate) checked: CheckPolls,
}

impl<T> Ended<T> {
    /// The exit of a run over the tenure: 0 where the tenure opened, its log's opening and its run each returned `Ok`, the frame's check behind the run ([`Tenure::whole`]) read the volume whole with its log still open, and its shut returned `Ok`; and 1 otherwise, which is where `cut` holds a cut.
    pub(crate) fn exit(&self) -> i32 {
        i32::from(self.cut.is_some())
    }
}

/// What a reading of the drain makes of a capture mutex that its one try does not take.
enum Busy {
    /// A step of the drain follows the reading: the mutex's holder is left that step, and the reading ends nothing.
    Waits,
    /// No step follows the reading: behind the last permitted step no reading of the log stands, and a run is not kept over a log that was not read.
    Cuts,
}

/// What one reading of a tenure finds of the drain behind a run that returned `Ok`.
enum Drain {
    /// The drain goes on: a sealed block waits for the count of its write, with the blocks this reading counts written, or with `None` where one try of the capture mutex did not take it.
    Going(Option<u64>),
    /// The drain is done: one take of the capture mutex read the log open and each block it sealed written.
    Done,
    /// The drain failed, with the cut of what ended it.
    Failed(Cut),
}

/// What fails a drain whose log does not read open.
const UNREAD: &str = "suffix: the log does not read open behind the run";

/// One reading of `volume` for the drain behind a run that returned `Ok`, which takes no step of the rig. It is the one statement of what ends that drain: the drain's steps and the check behind them both read it. The conditions are read in this order, and the first that holds is the reading's answer: a read failure of the rig, a volume that is lost or whose metadata is no longer open, a readiness other than `Live`, and the log, at one try of the capture mutex by the try a membership change makes. The loss is read ahead of the readiness, which a loss withdraws, and the log is not read behind an earlier condition, since that try closes the log on a poisoned mutex. Each of the first three fails the drain with its cut, as does a log that never opened or is no longer open. An open log whose every sealed block reads written in that one take ends the drain done, and an open log with a sealed block unwritten leaves it going. The two readers differ in one arm, a capture mutex that the try does not take, which `busy` names: [`Busy::Waits`] leaves the drain going and [`Busy::Cuts`] fails it.
fn drain<'a, R: Rig<'a>>(rig: &R, volume: &RigVolume<'_, 'a, R::Disk>, busy: Busy) -> Drain {
    if let Some(failure) = misread(rig) {
        return Drain::Failed(Cut::new(failure));
    }
    let (lost, metadata) = (volume.is_lost(), volume.metadata_outcome());
    if lost || metadata != MetadataOutcome::Open {
        let metadata = label(&metadata);
        let ended = format!("volume lost {lost}, metadata {metadata}");
        return Drain::Failed(Cut::new(ended));
    }
    let readiness = volume.readiness();
    if readiness != Readiness::Live {
        return Drain::Failed(Cut::new(format!("volume readiness {readiness:?}")));
    }
    let pool = volume.storage().live_pool();
    let taken = pool.and_then(|pool| tenure_form::membership(pool).ok());
    match (taken.as_deref().map(|capture| read(&capture.suffix)), busy) {
        (Some((Journal::Open, Some(log))), _) if log.sealed == log.written => Drain::Done,
        (Some((Journal::Open, Some(log))), _) => Drain::Going(Some(log.written)),
        (Some(_), _) => Drain::Failed(Cut::new(UNREAD)),
        // The arm in which the two readers differ, each for the reason its variant of `Busy` states.
        (None, Busy::Waits) => Drain::Going(None),
        (None, Busy::Cuts) => Drain::Failed(Cut::new(UNREAD)),
    }
}

/// One reading of the drain for its steps, as [`drain`] reads it with a step to follow: `None` while the drain goes on with no block counted written since the reading before, and else what the reading found, which is `Going` where the log counted a block written since then.
fn progressed<'a, R: Rig<'a>>(
    rig: &R,
    volume: &RigVolume<'_, 'a, R::Disk>,
    counted: &mut Option<u64>,
) -> Option<Drain> {
    match drain(rig, volume, Busy::Waits) {
        Drain::Going(written) if counted.is_some() && written > *counted => {
            *counted = written;
            Some(Drain::Going(written))
        }
        Drain::Going(written) => {
            *counted = counted.or(written);
            None
        }
        ended => Some(ended),
    }
}

/// Steps the tenure behind a run that returned `Ok` until each block its log sealed reads written, as a unit command's own poll steps it: one step of the rig a turn, under the rig's patience for each of `blocks` writes at the most, the blocks the tenure's bounds let the log hold unwritten. A run can return on the poll that delivered the end of a block's write, with that end not yet counted: the volume's writer counts it at its next stage, and a failure it counts past its retries ends the metadata there. The tenure is read once ahead of each block's wait and again behind every step, as [`drain`] reads it, so the step the patience allowed last is read as each step before it, and a tenure that needs no step takes none. A reading that finds the drain done ends the steps with `Ok`, and one that finds it failed ends them with its cut, which is so the cut of that reading also where a later reading would not find it again. A capture mutex that a reading's try does not take ends nothing while a step is left. Behind the last permitted step the tenure is read once more, with no step between, as the check that has no step to follow. No figure of a run is taken here.
///
/// # Errors
///
/// The cut of the first reading that failed: `read-step` with a read failure of the rig, `volume lost L, metadata M` for a volume that is lost or whose metadata is no longer open, `volume readiness R` for a readiness other than `Live`, and `suffix: the log does not read open behind the run` for a log that never opened or is no longer open, and behind the last permitted step also for a capture mutex that one try does not take. `journal: a sealed block stands unwritten behind the run` where the reading behind the last permitted step still finds a sealed block unwritten.
fn drained<'a, R: Rig<'a>>(
    rig: &mut R,
    volume: &mut RigVolume<'_, 'a, R::Disk>,
    blocks: usize,
) -> Result<(), Cut> {
    let (mut out, mut counted) = (Vec::with_capacity(EVENTS), None);
    for _ in 0..blocks.max(1) {
        let quiet = progressed(rig, volume, &mut counted).or_else(|| {
            waited::<R, _>(|| {
                poll(rig, volume, &mut out);
                progressed(rig, volume, &mut counted)
            })
        });
        match quiet {
            Some(Drain::Done) => return Ok(()),
            Some(Drain::Failed(cut)) => return Err(cut),
            Some(Drain::Going(_)) => {}
            None => break,
        }
    }
    match drain(rig, volume, Busy::Cuts) {
        Drain::Done => Ok(()),
        Drain::Failed(cut) => Err(cut),
        Drain::Going(_) => Err(Cut::new(
            "journal: a sealed block stands unwritten behind the run",
        )),
    }
}

/// A rig whose every step counts itself in a tenure's [`Clock`] ahead of the step of the rig under it. The check behind a run steps the tenure through it, so the tenure's clock goes on through those steps by the count that the pass's rig left, and a stage that the volume's writer set to try again a nanosecond on comes due in them. It reports a clock that has moved as far as it may as a read failure of its own, with [`AGED`], ahead of a failure of the rig under it.
struct Counting<'r, 's, R> {
    rig: &'r mut R,
    clock: &'r Clock,
    storage: &'s Storage<TestPlatform>,
}

impl<'a, R: Rig<'a>> Rig<'a> for Counting<'_, '_, R> {
    type Disk = R::Disk;

    const PATIENCE: Patience = R::PATIENCE;

    fn attach<'v>(
        &mut self,
        storage: &'v Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> RigVolume<'v, 'a, Self::Disk> {
        self.rig.attach(storage, authority)
    }

    fn step(&mut self, volume: &mut RigVolume<'_, 'a, Self::Disk>, out: &mut Vec<ReadEvent<'a>>) {
        self.clock.poll(self.storage);
        self.rig.step(volume, out);
    }

    fn read_failure(&self) -> Option<String> {
        match self.clock.aged() {
            true => Some(AGED.to_owned()),
            false => self.rig.read_failure(),
        }
    }

    fn fault(&mut self, volume: RigVolume<'_, 'a, Self::Disk>, captured: Checkpointed) {
        self.rig.fault(volume, captured);
    }

    fn close(&mut self, volume: RigVolume<'_, 'a, Self::Disk>) {
        self.rig.close(volume);
    }
}

/// One read of `volume` behind the last sealed block's write and ahead of the close: the first unit of the checkpoint that the tenure's first Publish named is read back from its slot under `set`, through `kept`, the twin of the published stage that the log's opening kept with its units ([`published`]), and the bytes the read returns are held to the twin's first unit, which the opening held to the bytes of the stage it wrote. The tenure is then read once more as the drain reads it. The read is a command the device has to take, so a device that was lost while the tenure sent it nothing fails it: its submit is refused, the volume reads lost from then on, and the reading behind the read cuts the tenure with the drain's own words for a lost volume. That holds where the volume's driver shows its loss to a submit alone, as under the cell of the kind's start commit, whose wrapper of the driver forwards no latched loss; over this tree's cell the drain's first reading asks the driver and cuts such a tenure ahead of this read.
///
/// # Errors
///
/// The cut of the reading behind the read, as [`drain`] words it, or `checkpoint-unit 0: read` with what ended the read where that reading found the tenure whole: the refusal or the failure of the command, `unfinished` for a wait the rig's patience ended, or `other bytes` for a read that returned other bytes than the unit's.
fn read_back<'s, 'a, R: Rig<'a>>(
    rig: &mut R,
    volume: &mut RigVolume<'s, 'a, R::Disk>,
    set: &PossiblyNamed,
    kept: &mut StagedCheckpoint,
) -> Result<(), Cut> {
    let slot = kept.slot();
    let read = commanded(rig, volume, kept, |volume, _| {
        Ok(volume.stage_unit_read(set, (slot, 0)))
    });
    let read = match read {
        Ok(UnitDone::Read { .. }) if kept.unit_verified(0) => Ok(()),
        Ok(UnitDone::Read { .. }) => Err("other bytes".to_owned()),
        Ok(done) => Err(format!("{done:?}")),
        Err(why) => Err(why),
    };
    match drain(rig, volume, Busy::Cuts) {
        Drain::Failed(cut) => Err(cut),
        Drain::Done | Drain::Going(_) => {
            read.map_err(|why| Cut::new(format!("checkpoint-unit 0: read {why}")))
        }
    }
}

impl<'s, 'a, D: Disk> Tenure<'s, 'a, D> {
    /// The check behind a run over the tenure that returned `Ok`, ahead of the shut: [`tenured`] makes it, and a caller of [`open`], [`Tenure::log`] and [`shut`] makes it itself. The tenure is stepped until each block its log sealed reads written, as [`drained`] states, for each of the blocks that the tenure's bounds let the log hold unwritten. Behind a drain that a reading found done the check makes one read of the volume ([`read_back`]), and its answer is that read's: `Ok` where the unit read back equal and the tenure still reads whole behind it; a tenure whose log never opened keeps no stage and reads nothing. Each step of the check counts itself in the tenure's clock ([`Counting`]), as each step of the pass's rig did, so the clock goes on through the check. A tenure that the check cut is still its caller's to shut. `rig` is the rig the tenure opened over, or an adapter over it, as [`open`] states.
    ///
    /// # Errors
    ///
    /// The cut of [`drained`], or the cut of [`read_back`].
    pub(crate) fn whole<R: CellRig<'a, Disk = D>>(&mut self, rig: &mut R) -> Result<(), Cut> {
        self.whole_counted(rig).1
    }

    /// [`whole`](Self::whole) with the polls that the check counted in the tenure's clock: those of its drain, and those of its read behind the drain, which is none where the drain cut the tenure.
    pub(crate) fn whole_counted<R: CellRig<'a, Disk = D>>(
        &mut self,
        rig: &mut R,
    ) -> (CheckPolls, Result<(), Cut>) {
        let (storage, blocks) = (self.volume.storage(), self.bounds.limits.queue_blocks);
        let Self {
            volume,
            set,
            first,
            clock,
            ..
        } = self;
        let began = clock.polls();
        let mut counting = Counting {
            rig,
            clock,
            storage,
        };
        let drained = drained(&mut counting, volume, blocks);
        let behind = counting.clock.polls();
        let read = drained.and_then(|()| match (set.as_ref(), first.as_mut()) {
            (Some(set), Some(kept)) => read_back(&mut counting, volume, set, kept),
            _ => Ok(()),
        });
        let polls = CheckPolls {
            drain: behind - began,
            read: counting.clock.polls() - behind,
        };
        (polls, read)
    }
}

/// Runs `run` over one tenure of `plan` in the state directory `dir`, which the open admits under `lock` as [`open`] states: a holder of the frame's own, the cold open, which builds the plan's storage into that holder, the log's opening under the plan's bounds, `run` over the tenure with its log open, and the shut. A plan whose storage is refused ends the frame with the cut `shape` and that refusal, with no session drawn. `run` is not called there, where the tenure did not open or where its log reads not open. Behind a `run` that returned `Ok`, the frame makes the check [`Tenure::whole`]: it steps the tenure until each sealed block reads written, each step counted in the tenure's clock as a step of the pass's rig is, reads the first unit of the log's first checkpoint back and holds the bytes that read returns to the unit's, and ends with a cut and no run value where a reading of those steps finds a read failure of the rig, a volume that is lost, metadata that is no longer open, a readiness that left `Live` or a log that does not read open, where the reading behind the last of them finds a sealed block unwritten or does not take the capture mutex, and where the read fails or returns other bytes: a block write that failed past its retries ends the metadata behind the acknowledgments of its fills, and a log that closed dropped the records of its open block. The frame keeps the value of a run that returned `Ok` over a volume that check read whole, also where the shut behind it fails, and drops the value of a run that the check cut. A tenure that opened is shut at every return of its log's opening and of `run`. A `run` the frame did not call and a run value it does not hand back are dropped behind that shut's return, so an unwind out of either's drop finds the shut returned: where it returned `Ok` the volume is closed and its driver stopped, and where it returned a cut the unwind takes that cut with it. An unwind out of `admit`, of the log's opening, of `run` or of the check behind it skips the shut, and the volume drops with no close and no stop of its driver through the rig. `rig` drives no other live tenure, and a plan of a shape with no CPU pair can panic at the storage's build, both as [`open`] states.
pub(crate) fn tenured<'a, R: CellRig<'a>, T>(
    rig: &mut R,
    lock: Option<&OwnerLock>,
    dir: &Path,
    plan: &Planned,
    admit: &mut dyn FnMut() -> Result<(), Cut>,
    run: impl for<'s> FnOnce(&mut R, &mut Tenure<'s, 'a, R::Disk>) -> Result<T, Cut>,
) -> Ended<T> {
    let unopened = |session, cut| Ended {
        session,
        ran: None,
        cut: Some(cut),
        checked: CheckPolls::default(),
    };
    let holder = Holder::default();
    let (session, opened) = open(rig, lock, dir, plan, &holder, admit);
    let mut tenure = match opened {
        Ok(tenure) => tenure,
        Err(cut) => return unopened(session, cut),
    };
    let opened = tenure.log(rig, admit);
    // A `run` that is not called stays this function's parameter, which drops behind the shut.
    let ran = match opened {
        Ok(()) => run(rig, &mut tenure),
        Err(cut) => Err(cut),
    };
    let checked = ran.as_ref().ok().map(|_| tenure.whole_counted(rig));
    let (checked, unsound) = checked.map_or((CheckPolls::default(), None), |(polls, read)| {
        (polls, read.err())
    });
    let stopped = shut(rig, tenure.volume);
    let (ran, cut) = match (ran, unsound) {
        (Ok(ran), None) => (Some(ran), stopped.err()),
        (Ok(unreturned), Some(cut)) => {
            let cut = cut.behind(stopped);
            drop(unreturned);
            (None, Some(cut))
        }
        (Err(cut), _) => (None, Some(cut.behind(stopped))),
    };
    Ended {
        session,
        ran,
        cut,
        checked,
    }
}
