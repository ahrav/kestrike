//! The tenure with an open suffix log: its cold open over a rig, the opening of its log over a store of its own, and its shut. The open makes the cell's cold steps in the cell's order, so with no log open a tenure of this module whose plan's layout is the cell's and a cold tenure of the cell send a device the same commands.
//!
//! - PUBLISH-BEFORE-SUFFIX: [`Tenure::log`] runs one capture pass over the tenure's membership, writes and reads back its checkpoint units and publishes it to the store ahead of the suffix's opening, so the suffix opens over a record that names a checkpoint. A log that reads not open ends the opening with a cut.
//! - NO-WARM-SUCCESSOR: the open retires the owner file and its authorization ahead of the attach, and the tenure writes neither, so no later open of the device by the cell is warm. That open takes the cell's cold arm over the roots this tenure wrote, which record its plan's prefix: where that prefix is another than the cell's, the cold arm is refused `FormatMismatch` until the device is zeroed.
//! - HELD-DIRECTORY: under the owner lock of its state directory the open admits that directory in the held form ([`admitted`]), so its overlap check and its retirement of the owner file act in the directory the lock holds, whatever takes that directory's name behind the admission, and the tenure keeps that form for every later read or write of its state ([`Tenure::dir`]).

use std::path::{Path, PathBuf};
use std::time::Instant;

use super::super::cell::binding::{
    OwnerLock, begin_replay, format, held_state, seal, state_held, window_open,
};
use super::super::cell::device::held_dir;
use super::super::cell::owner::{
    CellRig, Cut, EVENTS, Overlap, Refused, idle, overlap, revoke, variant,
};
use super::super::cell::state;
use super::layout::Planned;
use crate::failover::records::{Layout, ShardRecord};
use crate::failover::retire::Target;
use crate::storage::checkpoint::{
    Checkpoint, PossiblyNamed, StagedCheckpoint, SuffixBounds, open_suffix, publish,
};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store::{Client, Read};
use crate::storage::store_tests::record;
use crate::storage::warm_cycle::{Rig, RigVolume};
use crate::storage::{
    CaptureConfig, CaptureEntry, CaptureError, CapturePolicy, Disk, EngineBudget, MetadataOutcome,
    QuiesceProgress, ReadEvent, Readiness, ServingAuthority, Session, Storage, UnitDone,
    UnitRefused,
};

/// One reading of an open suffix log: the records it appended, the blocks it sealed and the blocks of them the volume wrote.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Logged {
    pub(crate) records: u64,
    pub(crate) sealed: u64,
    pub(crate) written: u64,
}

/// The reading of `storage`'s suffix log, or `None` where the log is not open, the storage is no longer live or one try of the capture mutex does not take it. The reading changes nothing: it publishes no due time to the volume's writer.
pub(crate) fn logged(storage: &Storage<TestPlatform>) -> Option<Logged> {
    let capture = storage.live_pool()?.capture_lock().ok()?;
    let (log, start) = (&capture.suffix, capture.suffix.recorded().start);
    log.is_open().then(|| Logged {
        records: log.next_seq(),
        sealed: log.head() - start,
        written: log.durable() - start,
    })
}

/// One open tenure of the module over a rig's volume: live behind a cold open, with its suffix log open once [`Tenure::log`] returned `Ok`.
///
/// The tenure's store is a simulated store that holds the tenure's shard record alone, seeded at the volume's session. The tenure keeps it, with the one possibly-named set its Publish settled, until its shut.
pub(crate) struct Tenure<'s, 'a, D: Disk> {
    pub(super) volume: RigVolume<'s, 'a, D>,
    layout: Layout,
    store: Option<Store>,
    dir: PathBuf,
}

impl<'s, 'a, D: Disk> Tenure<'s, 'a, D> {
    /// The shard record the tenure's store committed last, `None` until the log's opening seeded the store. Behind an opening that returned `Ok` it names the first checkpoint and the tenure's suffix.
    pub(crate) fn record(&self) -> Option<&ShardRecord> {
        self.store.as_ref().map(|store| store.read.value())
    }

    /// The tenure's volume beside its one possibly-named set, `None` until the log's opening seeded the store. The set is the one the first Publish settled, with that checkpoint's slot named: a capture pass of the tenure stages its units through it, so the pass reserves no slot the store's record names.
    pub(crate) fn parts(&mut self) -> Option<(&mut RigVolume<'s, 'a, D>, &mut PossiblyNamed)> {
        let store = self.store.as_mut()?;
        Some((&mut self.volume, &mut store.possible))
    }

    /// The tenure's state directory in the form its open admitted: under an owner lock the held form, which leads to the directory that lock holds while the lock lives, and else the name the open was given. A read or a write of the tenure's state goes by this path.
    pub(crate) fn dir(&self) -> &Path {
        &self.dir
    }
}

/// The directory an open acts in for the state directory `dir`. Under `lock`, the owner lock of that directory, it is the held form as the io2 case's stand admits it: `dir` passes the cell's admission for the lock, its name must still lead to the directory the lock holds, and the path returned leads through the lock's own descriptor, closed by `.` so that the directory itself is the path's last component. Where the cell's `held_state` is the lock's state path, as in the binding file's start form, the directory admitted is that path. With no lock it is `dir` by its name, for a rig whose state directory no other process reaches.
fn admitted(lock: Option<&OwnerLock>, dir: &Path) -> Result<PathBuf, Cut> {
    let Some(lock) = lock else {
        return Ok(dir.to_owned());
    };
    let named = held_dir(lock, dir)?;
    state_held(Some(lock), &named).map_err(Cut::new)?;
    let held = held_state(lock);
    Ok(if held == named { named } else { held.join(".") })
}

fn waited<'a, R: Rig<'a>, T>(mut attempt: impl FnMut() -> Option<T>) -> Option<T> {
    let (started, mut polls) = (Instant::now(), 0);
    while R::PATIENCE.allows(polls, started.elapsed()) {
        if let Some(done) = attempt() {
            return Some(done);
        }
        polls += 1;
    }
    None
}

fn label(outcome: &MetadataOutcome) -> String {
    format!("{:?}", crate::failover::report::Metadata::from(outcome))
}

/// `shut` ends a tenure's volume: it closes the volume and stops its driver. The close ends the volume's journal writer: the volume submits no block behind it, so a sealed block still queued and the records of the log's open block stay off the medium. A block write the device holds at the close may land, and the log keeps reading it unwritten. A close or a release that does not end leaves the volume with the rig, and the cut reads unproven.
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

/// Attaches `storage`'s volume under `authority`, formats it where it holds no format, and waits for it to read live. On a refusal `code` names it, and where the refused volume's shut fails `stop` names the failed step.
fn cold<'s, 'a, R: CellRig<'a>>(
    rig: &mut R,
    storage: &'s Storage<TestPlatform>,
    authority: ServingAuthority,
) -> Result<RigVolume<'s, 'a, R::Disk>, Refused> {
    let mut volume = rig.try_attach(storage, authority)?;
    let mut out = Vec::with_capacity(EVENTS);
    let opened = waited::<R, _>(|| {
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
        Some(Ok(())) => return Ok(volume),
        Some(Err(code)) => code,
        None if volume.metadata_outcome() == MetadataOutcome::Open => "Replay".to_owned(),
        None => "Bootstrapping".to_owned(),
    };
    Err(Refused::new(refusal).behind(shut(rig, volume)))
}

/// Opens a tenure of `plan` cold over `rig`'s volume, with `storage` a storage of `plan` and no log open, and returns the session the open drew beside the tenure or what refused it; the session is `None` where the open was refused ahead of the draw. The steps are those the cell's open takes with no owner file standing, in their order: the state directory `dir` is checked against the device's directory, the capacity against the shape and the metadata units of `storage` against the plan's layout, `admit` is read once ahead of the session's draw, the owner file of `dir` and its authorization are retired, and the volume is attached, formatted and brought live. A standing owner file is retired unread.
///
/// A caller that holds the owner lock of `dir` hands it as `lock`. The open then admits `dir` in the held form ahead of the overlap check, and that check and the owner file's retirement act in the directory the lock holds: a directory that takes `dir`'s name behind the admission keeps its owner file. With no lock every step goes by `dir`'s name.
///
/// # Errors
///
/// The cell's refusal of a `dir` that `lock` does not hold, the cut of `admit`, or the refusal's code with its reason and the failed step of the refused volume's shut.
pub(crate) fn open<'s, 'a, R: CellRig<'a>>(
    rig: &mut R,
    lock: Option<&OwnerLock>,
    dir: &Path,
    plan: &Planned,
    storage: &'s Storage<TestPlatform>,
    admit: &mut dyn FnMut() -> Result<(), Cut>,
) -> (Option<u64>, Result<Tenure<'s, 'a, R::Disk>, Cut>) {
    let mut session = None;
    let opened = (|| {
        if !dir.is_absolute() {
            return Err(Cut::new("state-directory"));
        }
        let dir = admitted(lock, dir)?;
        let device = rig.device_dir().map_err(Cut::from)?.to_owned();
        if overlap(&dir, &device) != Overlap::Apart {
            return Err(Cut::new("state-directory"));
        }
        let cap = rig.cap();
        if cap != plan.shape.bytes {
            return Err(Cut::new(format!("shape capacity {cap}")));
        }
        let units = storage.pool().descriptor().geometry.metadata_units();
        if units != plan.layout.units {
            return Err(Cut::new(format!("shape metadata units {units}")));
        }
        admit()?;
        let authority = rig.authority().map_err(Cut::from)?;
        session = Some(authority.session().get());
        revoke(&device, rig.serial())
            .and_then(|()| state::retire(&dir, state::OWNER))
            .map_err(|error| Cut::new(format!("owner-file {:?}", error.kind())))?;
        let volume = cold(rig, storage, authority).map_err(Cut::from)?;
        Ok(Tenure {
            volume,
            layout: plan.layout,
            store: None,
            dir,
        })
    })();
    (session, opened)
}

type Staging = Result<Result<(), UnitRefused>, CaptureError>;

/// Runs one unit command of a stage to its end: `stage` stages it, and the rig is stepped until the volume reports the command's end. A busy journal cell, a missing buffer, a command the volume does not admit now and a held capture mutex leave the command for the next step. A read failure of the rig ends the command with that failure, also where the poll that latched it delivered the command's end.
fn commanded<'s, 'a, R: CellRig<'a>>(
    rig: &mut R,
    volume: &mut RigVolume<'s, 'a, R::Disk>,
    staged: &mut StagedCheckpoint,
    mut stage: impl FnMut(&mut RigVolume<'s, 'a, R::Disk>, &mut StagedCheckpoint) -> Staging,
) -> Result<UnitDone, String> {
    use UnitRefused::{Buffer, Busy, Unadmitted};
    let (mut out, mut unstaged) = (Vec::with_capacity(EVENTS), true);
    let ended = waited::<R, _>(|| {
        if let Some(failure) = rig.read_failure() {
            return Some(Err(format!("read-step {failure}")));
        }
        if unstaged {
            match stage(volume, staged) {
                Ok(Ok(())) => unstaged = false,
                Ok(Err(Busy | Buffer | Unadmitted)) | Err(CaptureError::Unavailable) => {}
                Ok(Err(refused)) => return Some(Err(variant(&refused))),
                Err(error) => return Some(Err(variant(&error))),
            }
        }
        idle(rig, volume, &mut out);
        match unstaged {
            true => None,
            false => volume.take_unit_for(staged).map(Ok),
        }
    });
    let failed = rig.read_failure();
    let ended = failed.map_or(ended, |failure| Some(Err(format!("read-step {failure}"))));
    ended.unwrap_or_else(|| Err("unfinished".to_owned()))
}

/// The tenure's store: the client of a simulated store that holds the tenure's shard record alone, the tenure's one set of the slots that record may name, the read the store committed last, and the record's generation, owner and attempts.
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
fn first_pass(storage: &Storage<TestPlatform>, layout: Layout) -> Result<CapturePolicy, Cut> {
    let members = layout.entries as usize;
    let config = CaptureConfig {
        n_max: members,
        slot_bound: storage.pool().records().len(),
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

/// Walks pass `counter` over the membership of `volume`'s storage, stages its checkpoint in a free slot of `store`'s set, writes each unit and reads it back behind a reading of `admit`, proves the cut intact and publishes the checkpoint. Behind `Ok`, `store.read` is the record that names it.
fn published<'a, R: CellRig<'a>>(
    rig: &mut R,
    volume: &mut RigVolume<'_, 'a, R::Disk>,
    store: &mut Store,
    counter: u32,
    admit: &mut dyn FnMut() -> Result<(), Cut>,
) -> Result<(), Cut> {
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
    Ok(())
}

impl<'s, 'a, D: Disk> Tenure<'s, 'a, D> {
    /// Opens the tenure's suffix log under `bounds`, once. A simulated store is seeded with the shard record of the volume's session. Behind a reading of `admit`, one capture pass is started by the storage's own call, its checkpoint of the tenure's membership is written, read back and published to the store, and the pass ends, whatever its publication returned. The suffix then opens over the record that names that checkpoint.
    ///
    /// # Errors
    ///
    /// The cut of `admit`, the step that refused, `suffix: the log reads not open` where the store recorded the suffix and the log did not open under `bounds`, or `suffix: opened before` on a call behind one that seeded the store. The tenure stays attached at every return, for its caller to shut, and its log opens only in a call that returns `Ok`. A refusal behind the cut's proof leaves the suffix required and not open, so every later fill is refused.
    pub(crate) fn log<R: CellRig<'a, Disk = D>>(
        &mut self,
        rig: &mut R,
        bounds: SuffixBounds,
        admit: &mut dyn FnMut() -> Result<(), Cut>,
    ) -> Result<(), Cut> {
        if self.store.is_some() {
            return Err(Cut::new("suffix: opened before"));
        }
        let storage = self.volume.storage();
        let store = (self.store).insert(Store::seeded(self.volume.tenure(), self.layout)?);
        admit()?;
        let mut policy = first_pass(storage, self.layout)?;
        let free = store.possible.free_slot().is_some();
        let counter = match storage.try_start_capture(&mut policy, 0, false, false, free) {
            Ok(Some(started)) => started.counter,
            Ok(None) => return Err(Cut::new("capture-start: no pass is due")),
            Err(error) => return Err(Cut::new(format!("capture-start {error:?}"))),
        };
        let checkpointed = published(rig, &mut self.volume, store, counter, admit);
        let finished = storage.finish_capture(&mut policy, counter);
        checkpointed?;
        finished.map_err(|error| Cut::new(format!("capture-finish {error:?}")))?;
        let (set, held) = (&mut store.possible, (store.read.clone(), store.own));
        let opened = open_suffix(&mut store.client, set, held, (storage, &[]), bounds);
        let (read, opened) = opened.map_err(|refused| Cut::new(format!("suffix {refused:?}")))?;
        store.read = read;
        match opened {
            true => Ok(()),
            false => Err(Cut::new("suffix: the log reads not open")),
        }
    }
}

/// What a tenure left: the session its open drew, what its run returned, and the step that ended it early.
#[derive(Debug)]
pub(crate) struct Ended<T> {
    pub(crate) session: Option<u64>,
    pub(crate) ran: Option<T>,
    pub(crate) cut: Option<Cut>,
}

impl<T> Ended<T> {
    /// The exit of a run over the tenure: 0 where the tenure opened with its log open, its run returned over a volume that is neither lost nor past its metadata's end, and its shut ended, and 1 otherwise.
    pub(crate) fn exit(&self) -> i32 {
        i32::from(self.cut.is_some())
    }
}

/// Runs `run` over one tenure of `plan` in the state directory `dir`, which the open admits under `lock` as [`open`] states: the storage, the cold open, the log's opening under the plan's bounds, `run` over the tenure with its log open, and the shut. `run` is not called where the tenure did not open or its log reads not open. Behind a `run` that returned `Ok`, a volume that is lost or whose metadata is no longer open ends the frame with a cut: a block write that failed past its retries ends the metadata behind the acknowledgments of its fills. A tenure that opened is shut at every return of its log's opening and of `run`; an unwind out of `admit`, of the log's opening or of `run` skips the shut, and the volume drops with no close and no stop of its driver through the rig.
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
    };
    let storage = match plan.storage() {
        Ok(storage) => storage,
        Err(why) => return unopened(None, Cut::new(format!("shape {why}"))),
    };
    let (session, opened) = open(rig, lock, dir, plan, &storage, admit);
    let mut tenure = match opened {
        Ok(tenure) => tenure,
        Err(cut) => return unopened(session, cut),
    };
    let opened = tenure.log(rig, plan.bounds, admit);
    let ran = opened.and_then(|()| run(rig, &mut tenure)).and_then(|ran| {
        let (lost, metadata) = (tenure.volume.is_lost(), tenure.volume.metadata_outcome());
        let cut = || Cut::new(format!("volume lost {lost}, metadata {}", label(&metadata)));
        let whole = !lost && metadata == MetadataOutcome::Open;
        whole.then_some(ran).ok_or_else(cut)
    });
    let stopped = shut(rig, tenure.volume);
    let (ran, cut) = match ran {
        Ok(ran) => (Some(ran), stopped.err()),
        Err(cut) => (None, Some(cut.behind(stopped))),
    };
    Ended { session, ran, cut }
}
