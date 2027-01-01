//! Replays the committed traces of one projection of the joins, `captureSuffix` of `quint/joins.qnt`, against one
//! storage: its capture pass, its suffix log and the store's record, driven through the capture model's and the suffix
//! model's drivers together. The child module `pass` replays those of a second projection, `passPublication`, over the same
//! world and through the prefix model's driver as well. The child module `closed` replays two runs of `suffixClosed` of
//! `quint/suffix.qnt` over the same world.
//!
//! Each trace under `join_replay_fixtures` is one directed run, from the initial state to the first state at which its
//! witness holds: five runs, 82 steps together. The storage is the capture replay's, three slots over four payload
//! units. A volume over a simulated device holds it, under a layout whose prefix ends in four delta blocks. The media and
//! the store double outlive the volume at a `lose`, and the storage supplies record layout and extent offsets at
//! recovery. Four blocks lie below the least region of `open_suffix`, so the log opens by
//! `open_suffix_under_refused_bounds`, over the ends of a warm load that the replay assumes and does not run.
//!
//! # The driver
//!
//! One production call serves a `publish`, a `remove` or a `start`, which both models take. The capture driver makes it,
//! and the suffix driver observes the record or the cut that it left in the log. `complete` is the one other such step:
//! the capture driver finishes the pass, and then the suffix driver publishes its cut.
//!
//! | Joint step | Calls |
//! | --- | --- |
//! | `bind(slot, unit)` | the claim cursor pointed at `slot`, a reservation, and its record streamed through the volume |
//! | `publish(slot)` | the publication of the slot's fill, which appends the INSERT |
//! | `start` | a capture start, which seals the cut |
//! | `remove(slot)`, taken | one eviction step, whose victim must be `slot`'s entry and which appends the REMOVE |
//! | `remove(slot)`, refused | the eviction answers `Commit::History`; the driver appends the REMOVE that it expects by a call of its own, which the log refuses at the reserved end |
//! | `release(slot)` | one certification of the slots, then service until a retired slot returns, which must be `slot` |
//! | `scan` | one slot through `capture_next` |
//! | `complete` | the pass's proof and finish, then the stage and the publication of its cut in the store's record; then the driver hands the settled floor to the log by `SuffixLog::covered` |
//! | `seal` | the open block sealed |
//! | `blockDone` | the volume's ticks until the durable prefix passes the front block |
//! | `certify` | the certified end written to the store's record; then the driver hands it to the log by `SuffixLog::certified`, and the volume takes the end read back from the record |
//! | `extend` | the reserved end moved one block in the store's record, then in the log |
//! | `land` | the device's execution of the front block's write, whose completion is never posted |
//! | `lose` | the log's unread blocks read, then the volume and the capture driver dropped |
//! | `recover` | a load of the named checkpoint and the record's suffixes from the media, which installs nothing |
//!
//! `idOf` and `startCut`, the projection's own maps between the models, stand against the id that the join driver gave
//! each publication, the suffix model's `nextId` ahead of the publish, and against the cut that the start sealed. The
//! pass's proof names the cut that the pass kept, at each `complete`.
//!
//! # What is compared
//!
//! - Ahead of a `lose`, the capture model's variables as the capture replay compares them, where the slot of a bound entry
//!   is filling, and the suffix model's as the suffix replay does, but for the bytes of a pending block. A comparison that
//!   took the block would make the volume's own write of it a resend, so its bytes are read on the medium once it lands.
//!   What the log still holds behind the last state that a volume serves is read there, in no step of the models. The
//!   suffix model's `live` set stands against the entries that the capture driver published.
//! - Ahead of a `lose` and in neither single replay: what the side list of the pass in flight holds, by value;
//!   the held units once more, by the positions that the retired slots' own words name; and the words that wake the volume
//!   for the log, which are read ahead of each call by which the driver itself would publish them. A `certify` holds the
//!   certified end that the volume took to the model's.
//! - At a `lose`, the region's units and the stored record. The capture model's record is held to the recorded state ahead
//!   of it, and the phase to the dropped volume: neither reads the storage.
//! - At a `recover`, the region's units, the checkpoint that the record names, and the load: its source, its entries and
//!   their records on the medium, read by the record's own reader, the fingerprint and the destination that an install
//!   would bind each entry by, the entries it excludes, the counts of superseded and
//!   dropped records, which are 0 at each, the damage, the conflict and the suffixes with the end and the tail hole that
//!   the load reads. Each load reads as the next tenure. The rule by which a volume raises a certified end behind a load
//!   is not called.
//! - The suffix model's event against the step, and `idOf` against the driver's own names, which no storage answers. The
//!   sealed block shows whose INSERT it holds.
//!
//! `witnessSavedKept` reads the suffix model's `payload` from the trace, and no replay compares it. A pending block's
//! `command` and `damaged` are not compared. Both are checked on the empty and the intact region units of these runs.
//!
//! # What is not reached
//!
//! No owner and no owner thread run, and no takeover fences the lost tenure. No trace abandons a pass, installs a load or
//! takes a step behind one. No publication is refused, and no block lands behind a `lose`: the driver has a call for
//! neither. The model lets a removed entry's unit return without a `certify`, where the storage waits
//! for the certified end.

macro_rules! unit_test {
    ($($test:tt)*) => { $crate::library_unit_test! { $($test)* } };
}

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::Ordering;

use serde_json::Value;

use super::capture_replay_tests::{self as capture, SLOTS, int, parsed};
use super::checkpoint::tests::{SESSION, open_suffix_under_refused_bounds, read};
use super::checkpoint::{PossiblyNamed, SuffixBounds, certain_end};
use super::device::BufferArena;
use super::device::sim::{Media, media};
use super::extent::ExtentLocator;
use super::keyops_replay_tests::{altered, n, text};
use super::owner_fixture::storage_from_configs;
use super::publish_tests::{index_config, storage_config};
use super::recovery::checkpoint::Chunk;
use super::recovery::checkpoint_tests::{canonical, routing};
use super::recovery::suffix::{SuffixLog, sealed_cut};
use super::recovery::{
    Capture, CaptureEntry, CaptureError, GuardedLoad, LSN_SHIFT, LoadLimits, reusable,
};
use super::store::Client;
use super::store::sim::{MemLog, Shared};
use super::suffix_replay_tests::{self as suffix, Mutation};
use super::test_platform::TestPlatform;
use super::volume_fixture::{Device, MEDIA, arena_with, device_byte};
use super::warm_sim::release_capture;
use super::{DELTA_REPLAY_PLANT, DeltaReplayPlant, IO_UNIT, ServingAuthority, Session, Storage};
use crate::failover::records::{FIRST_SLOT_UNIT, Layout, NamedCheckpoint};
use crate::failover::retire::Target;
use crate::index::{IndexConfig, Prefetch};
use crate::replay_trace::digest;

/// One witness of the projection: its committed trace, the steps the trace records and the SHA-256 of its recipe, the
/// compact JSON text of the array under `#meta`.
struct Run {
    witness: &'static str,
    json: &'static str,
    steps: usize,
    recipe: &'static str,
}

macro_rules! runs {
    ($directory:literal; $($witness:literal: $steps:literal, $recipe:literal;)*) => {
        [$(Run {
            witness: $witness,
            json: include_str!(concat!($directory, "/", $witness, ".itf.json")),
            steps: $steps,
            recipe: $recipe,
        }),*]
    };
}

#[path = "closed_replay_tests.rs"]
mod closed;
#[path = "join_pass_replay_tests.rs"]
mod pass;

static RUNS: [Run; 5] = runs![
    "join_replay_fixtures";
    "witnessSavedExcluded": 18, "a7342920688f582fd5290305fd8cebf7dec509f3aaf01f1537ad9c211c5d251f";
    "witnessSavedKept": 16, "6925b1fad7fde02a4098148aa467288c08f59fdadd3845106da04441727bbfce";
    "witnessReuseAfterDurable": 25, "e602def5e553d80876b3cbcdea61a2a9f126909969d15db277cf71aacff59088";
    "witnessLostMidPass": 11, "c417d49de4affa8a8d702c1d1ce36cf6b0d62acef0c45a2a1636366b8a417d6b";
    "witnessRefusedInPass": 12, "112583b63cc4d9483cdb20d38c531189c476c66e67b858514b9af44f7196f6da";
];
/// The model files that a trace pins: the member of its record that holds the SHA-256 of the whole file, and the file.
const MODELS: [(&str, &[u8]); 3] = [
    (
        "model_sha256",
        include_bytes!("../../../../quint/joins.qnt"),
    ),
    (
        "capture_sha256",
        include_bytes!("../../../../quint/capture.qnt"),
    ),
    (
        "suffix_sha256",
        include_bytes!("../../../../quint/suffix.qnt"),
    ),
];
/// The steps of the traces by the action they take, a refused one under its own name.
const TAKEN: [(&str, usize); 15] = [
    ("bind", 11),
    ("blockDone", 11),
    ("certify", 1),
    ("complete", 3),
    ("extend", 1),
    ("land", 2),
    ("lose", 4),
    ("publish", 11),
    ("recover", 4),
    ("refusedRemove", 1),
    ("release", 1),
    ("remove", 4),
    ("scan", 9),
    ("seal", 14),
    ("start", 5),
];
/// The block of the REMOVE of `witnessReuseAfterDurable`.
const REMOVAL: u64 = 2;
/// The projection's `UNCERTIFIED`.
const UNCERTIFIED: u64 = 4;
/// The variables of the suffix model in a joint state.
const SUFFIX: &str = "joinsCase::S::";
/// The capture model's one variable that the replay reads.
const CAPTURE: &str = "joinsCase::C::st";

/// How the replay drives the joint steps: as the table of the module doc says, or with the one departure of a control.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Driver {
    Faithful,
    /// The suffix driver appends the INSERT of a `publish`, and the capture driver makes no call.
    PublishBySuffix,
    /// The volume never learns the certified end that a `certify` records.
    CertifyUnadopted,
    /// The suffix driver lands the block [`REMOVAL`] and acknowledges it to the log, and the volume makes no tick for it.
    TickDropped,
    /// A `land` makes no call.
    LandDropped,
    /// The slot that a `remove` retires waits for the block ahead of the REMOVE's.
    PositionEarly,
    /// The refused `remove` releases the pass in flight.
    PassReleased,
    /// The load of a `recover` reads the named checkpoint and no suffix.
    SuffixUnread,
    /// The load of a `recover` reads the slot that the record named ahead of the pass's publication.
    StaleSlot,
    /// The unit of the last entry of the checkpoint is zero on the medium ahead of the load of a `recover`.
    PayloadLost,
}

/// One joint step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    /// A step whose call the capture driver makes.
    Capture(capture::Step),
    Seal,
    Land,
    BlockDone,
    Certify,
    Extend,
    Lose,
    Recover,
}

impl Step {
    /// The step a recipe entry names, as `bind(0, 1)`, `publish(0)` or `seal`, over the slots and the units that the
    /// projection's `step` picks.
    fn parse(entry: &str) -> Option<Self> {
        use capture::Step::{Bind, Publish, Release, Remove};
        Some(match entry {
            "seal" => Self::Seal,
            "land" => Self::Land,
            "blockDone" => Self::BlockDone,
            "certify" => Self::Certify,
            "extend" => Self::Extend,
            "lose" => Self::Lose,
            "recover" => Self::Recover,
            // The capture model's own crash and load are no steps of the projection.
            "crash" | "load" => return None,
            _ => Self::Capture(match capture::Step::parse(entry)? {
                Bind { unit: 0 | 3, .. }
                | Bind { slot: 2, .. }
                | Publish(2)
                | Remove(2)
                | Release(2) => return None,
                step => step,
            }),
        })
    }
}

/// The trace with its ITF values plain, once its record names the digest of each of `models`, `joins.qnt` first, and a step
/// for each state behind the first.
fn pinned(json: &str, models: &[(&str, &[u8])]) -> Result<Value, String> {
    let ((_, joins), sources) = models.split_first().expect("the joint text");
    let trace = parsed(json, "joins", joins)?;
    for (member, source) in sources {
        if trace["#meta"]["joins"][*member] != digest(source) {
            return Err(format!("fixture {member}"));
        }
    }
    Ok(trace)
}

/// One joint state: the capture model's record, the suffix model's variables that its driver reads, and the whole state,
/// which holds the projection's own variables.
struct State<'t> {
    capture: &'t Value,
    suffix: suffix::State,
    joint: &'t Value,
}

impl<'t> State<'t> {
    fn read(trace: &'t Value, i: usize) -> Result<Self, String> {
        let joint = &trace["states"][i];
        Ok(Self {
            capture: &joint[CAPTURE],
            suffix: suffix::state_under(trace, i, SUFFIX)?,
            joint,
        })
    }
}

/// What a `recover` gives in the suffix model.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Recovered {
    recovered: Vec<Mutation>,
    excluded_ids: BTreeSet<u64>,
    superseded_ids: BTreeSet<u64>,
    dropped_ids: BTreeSet<u64>,
    damage: bool,
    conflict: bool,
}

/// What outlives the tenure: the store with its client and the possibly named set, the media, the suffix driver and what
/// stands for the joint ghosts.
struct Host {
    driver: Driver,
    store: Shared,
    client: Client<Shared, MemLog>,
    possible: PossiblyNamed,
    own: Target,
    session: u64,
    media: Media,
    suffix: suffix::Replay,
    /// The suffix id of each capture id's INSERT, which stands for the model's `idOf`.
    ids: BTreeMap<i64, u64>,
    /// The cut that the pass's start sealed, which stands for the model's `startCut`.
    start_cut: Option<u64>,
    /// The checkpoint that the record named at the start, and the one that it names now with the entries that the capture
    /// driver gave it.
    first: NamedCheckpoint,
    published: (NamedCheckpoint, Vec<CaptureEntry>),
}

impl Host {
    /// A store whose record names an empty checkpoint, with the session that the client activated over it, and media that
    /// hold that checkpoint beside an unwritten region.
    fn seeded(driver: Driver, limits: LoadLimits) -> Result<(Self, Session), String> {
        let (store, client, held, session) = suffix::activated(SESSION)?;
        let layout = suffix::replay_layout();
        let named = held.value().checkpoint;
        let first = named.expect("the seeded record names one");
        let image = suffix::empty_image(&layout, first);
        let (media, slots) = (media(MEDIA), FIRST_SLOT_UNIT as usize * IO_UNIT);
        media.borrow_mut()[slots..image.len()].copy_from_slice(&image[slots..]);
        let host = Self {
            driver,
            store,
            client,
            possible: PossiblyNamed::new((session.shard(), session.get()), layout, named),
            own: session.target(),
            session: session.get(),
            media,
            suffix: suffix::Replay::over(UNCERTIFIED, limits),
            ids: BTreeMap::new(),
            start_cut: None,
            first,
            published: (first, Vec::new()),
        };
        Ok((host, session))
    }

    /// The bytes of the layout's prefix.
    fn prefix(&self) -> usize {
        self.possible.layout().units as usize * IO_UNIT
    }

    /// Runs `f` over the suffix driver and its world, whose capture is `capture`.
    fn world<T>(
        &mut self,
        capture: &mut Capture,
        f: impl FnOnce(&mut suffix::Replay, &mut suffix::World<'_>) -> T,
    ) -> T {
        let prefix = self.prefix();
        let mut world = suffix::World {
            capture,
            image: &mut self.media.borrow_mut()[..prefix],
            client: &mut self.client,
            possible: &mut self.possible,
            own: self.own,
        };
        f(&mut self.suffix, &mut world)
    }

    /// Compares the driver's identity map and start cut with the model's in the joint state `st`.
    fn ghosts(&self, st: &State<'_>) -> Result<(), String> {
        let own = self.ids.iter();
        let own: serde_json::Map<_, _> = own
            .map(|(id, own)| (id.to_string(), (*own).into()))
            .collect();
        if st.joint["idOf"] != Value::Object(own) {
            return Err("identity map".into());
        }
        let cut = self.start_cut.map_or(-1, |cut| cut as i64);
        match st.joint["startCut"] == cut {
            true => Ok(()),
            false => Err("start cut".into()),
        }
    }
}

/// A heap storage of the capture replay's shape over `layout`'s prefix, whose clock repeats one sample.
fn heap(layout: &Layout) -> Storage<TestPlatform> {
    let mut config = storage_config(SLOTS);
    super::owner_fixture::grow_prefix(&mut config.volume, layout.units);
    let index = IndexConfig {
        fills: &[4],
        ..index_config(&[SLOTS], (1, 1), 2)
    };
    storage_from_configs(&config, &index)
}

/// The serving tenure: its storage, the volume that holds it and the capture driver over it.
struct Tenure<'s, 'a> {
    storage: &'s Storage<TestPlatform>,
    dev: Device<'s, 'a>,
    capture: capture::Replay<'s, 'a>,
}

impl<'s, 'a> Tenure<'s, 'a> {
    /// Attaches a volume over the host's media to `storage` under `session`, and opens the suffix log over the stored
    /// record.
    fn attached(
        host: &mut Host,
        storage: &'s Storage<TestPlatform>,
        buffers: &'a BufferArena<TestPlatform>,
        session: Session,
    ) -> Result<Self, String> {
        let layout = *host.possible.layout();
        let authority = ServingAuthority::fixture_under(session).laid_out(layout);
        let dev = Device::attached(storage, buffers, host.media.clone(), authority);
        let held = (read(&mut host.client), host.own);
        let bounds = SuffixBounds {
            limits: suffix::replay_limits(UNCERTIFIED),
            step: 3,
            margin: 1,
        };
        let (client, possible) = (&mut host.client, &mut host.possible);
        let log = (storage, &[][..]);
        match open_suffix_under_refused_bounds(client, possible, held, log, bounds).0 {
            Ok((_, true)) => Ok(Self {
                storage,
                dev,
                capture: capture::Replay::new(storage, capture::Driver::Faithful),
            }),
            opened => Err(format!("open {opened:?}")),
        }
    }

    /// Runs `f`, which reads, over the suffix driver and its world, whose capture is the storage's. The words that wake
    /// the volume for the log stay as they stand.
    fn observed<T>(
        &self,
        host: &mut Host,
        f: impl FnOnce(&mut suffix::Replay, &mut suffix::World<'_>) -> T,
    ) -> T {
        let mut capture = (self.storage.pool().capture_lock()).expect("no other holder");
        host.world(&mut capture, f)
    }

    /// Runs `f`, the driver's own call on the log, as [`observed`](Self::observed) does, and publishes the log's wake
    /// words behind it, as each log call of the storage itself does. The storage's own calls ahead of `f` must have left
    /// the words standing, since this call would mend them.
    fn driven<T>(
        &self,
        host: &mut Host,
        f: impl FnOnce(&mut suffix::Replay, &mut suffix::World<'_>) -> Result<T, String>,
    ) -> Result<T, String> {
        self.woken(host)?;
        self.observed(host, |suffix, world| {
            let done = f(suffix, world);
            self.storage.pool().suffix_wake(world.log());
            done
        })
    }

    /// Requires the words that wake the volume for the log to stand as the log gives them: its due time, the stamp of its
    /// ends and that of its room.
    fn woken(&self, host: &mut Host) -> Result<(), String> {
        let pool = self.storage.pool();
        let room = &pool.journal_words().room;
        let stands = self.observed(host, |_, world| {
            let log = world.log();
            pool.suffix_due.load(Ordering::Relaxed) == log.due().unwrap_or(u64::MAX)
                && pool.suffix_stamp.load(Ordering::Relaxed) == log.ends_stamp()
                && room.load(Ordering::Relaxed) == log.room_stamp()
        });
        stands
            .then_some(())
            .ok_or_else(|| "suffix: wake words".into())
    }

    /// The suffix log as it prints.
    fn printed(&self, host: &mut Host) -> String {
        self.observed(host, |_, world| format!("{:?}", world.log()))
    }

    /// Whether the pass in flight may still submit a unit of its cut; `None` where no pass started.
    fn submits(&self) -> Option<Result<(), CaptureError>> {
        let counter = self.capture.counter?;
        Some(self.storage.submit_capture_unit(counter, || ()))
    }

    /// Reads what the log still holds behind `st`, the last state that this tenure serves.
    fn drained(&self, host: &mut Host, st: &suffix::State) -> Result<(), String> {
        let last = st.clone();
        let drained = self.driven(host, |suffix, world| suffix.drained(world, last));
        drained.map_err(|error| format!("suffix: {error}"))
    }

    /// Publishes the entry bound to `slot`. The storage appends the INSERT, which the suffix driver observes.
    fn publish(
        &mut self,
        host: &mut Host,
        slot: usize,
        (before, after): (&suffix::State, &suffix::State),
    ) -> Result<(), String> {
        let bound = self.capture.bound(slot).ok_or("publish without an owner")?;
        let swapped = host.driver == Driver::PublishBySuffix;
        if !swapped {
            let step = capture::Step::Publish(slot);
            self.capture.act_attached(&mut self.dev, step)?;
        }
        let (entry, unit) = self.capture.entry(bound).ok_or("publish of no entry")?;
        let insert = Mutation::insert(slot as u8 + 1, unit as u64, before.next_id);
        host.suffix.name((insert.id, insert.unit), entry.clone());
        host.ids.insert(bound, insert.id);
        if swapped {
            return self.driven(host, |suffix, world| {
                suffix.append(world, insert, (before, after))
            });
        }
        host.suffix.observe(insert, None);
        Ok(())
    }

    /// Evicts the entry of `slot`. The storage appends the REMOVE, which the suffix driver observes at the position that
    /// the retired slot waits for, or the eviction answers that the log refused it. The log then prints as it did, and the
    /// pass in flight may submit, ahead of the eviction and behind it. The driver appends the REMOVE that it expects by a
    /// call of its own, which the log refuses for the bound that the model's state reaches.
    fn remove(
        &mut self,
        host: &mut Host,
        slot: usize,
        (before, after): (&suffix::State, &suffix::State),
    ) -> Result<bool, String> {
        let live = self
            .capture
            .published(slot)
            .ok_or("remove without a member")?;
        let (_, unit) = self.capture.entry(live).ok_or("remove of no entry")?;
        let own = *host.ids.get(&live).ok_or("remove of no INSERT")?;
        let removal = Mutation::removal(slot as u8 + 1, unit as u64, own);
        let (printed, submits) = (self.printed(host), self.submits());
        let step = capture::Step::Remove(slot);
        if !self.capture.act_attached(&mut self.dev, step)? {
            if host.driver == Driver::PassReleased {
                assert!(release_capture(self.storage), "no pass to release");
            }
            if self.printed(host) != printed {
                return Err("a refused removal changed the log".into());
            }
            if submits != Some(Ok(())) {
                return Err("the pass could not submit before the refused removal".into());
            }
            if self.submits() != Some(Ok(())) {
                return Err("a refused removal released the pass".into());
            }
            self.driven(host, |suffix, world| {
                suffix.append(world, removal, (before, after))
            })?;
            return Ok(false);
        }
        let mut access = self.storage.pool().lock().ok_or("the pool gate")?;
        let mut tables = access.tables();
        let mut journal = tables.journal();
        if host.driver == Driver::PositionEarly {
            let ahead = journal.position(slot) - (1 << LSN_SHIFT);
            journal.retire(slot, Some(ahead), None);
        }
        let position = journal.position(slot);
        access.release();
        if position >> LSN_SHIFT != before.lsn_head {
            return Err("the retired slot waits for another block".into());
        }
        host.suffix.observe(removal, Some(position));
        Ok(true)
    }

    /// Runs `step`, which takes the suffix model's state `before` to `after`, and returns whether the storage took it.
    fn act(
        &mut self,
        host: &mut Host,
        step: Step,
        (before, after): (&suffix::State, &suffix::State),
    ) -> Result<bool, String> {
        let (storage, states) = (self.storage, (before, after));
        // The volume writes a block that no comparison took ahead of it.
        if matches!(step, Step::BlockDone | Step::Land)
            && !self.printed(host).contains("outstanding: None, sent: 0,")
        {
            return Err("the front block was taken ahead of its write".into());
        }
        match step {
            Step::Capture(capture::Step::Publish(slot)) => {
                self.publish(host, slot, (before, after))?;
            }
            Step::Capture(capture::Step::Remove(slot)) => {
                return self.remove(host, slot, (before, after));
            }
            Step::Capture(step) => {
                if step == capture::Step::Start {
                    // An unopened log seals its cut at 0, where no start of a trace does, so the cut read below is the
                    // start's own and not that of the seal ahead of it.
                    SuffixLog::default().seal_cut();
                }
                self.capture.act_attached(&mut self.dev, step)?;
                match step {
                    capture::Step::Start => {
                        host.start_cut = Some(sealed_cut());
                        host.suffix.counter = self.capture.counter;
                    }
                    capture::Step::Complete => self.publish_cut(host)?,
                    _ => {}
                }
            }
            Step::Seal => {
                self.driven(host, |suffix, world| {
                    suffix.act(world, suffix::Step::Seal, states)
                })?;
            }
            Step::Extend => {
                self.driven(host, |suffix, world| {
                    suffix.act(world, suffix::Step::Extend, states)
                })?;
            }
            Step::Certify => {
                self.driven(host, |suffix, world| {
                    suffix.act(world, suffix::Step::Certify, states)
                })?;
                if host.driver != Driver::CertifyUnadopted {
                    let record = read(&mut host.client);
                    self.dev
                        .volume
                        .certify_to(certain_end(record.value(), host.session));
                    if self.dev.volume.certified_to() != after.certified {
                        return Err("the volume took another certified end".into());
                    }
                }
            }
            Step::BlockDone if host.driver == Driver::TickDropped && before.durable == REMOVAL => {
                let done = suffix::Step::Complete(before.durable as i64);
                self.driven(host, |suffix, world| suffix.act(world, done, states))?;
            }
            Step::BlockDone => {
                let durable = |_: &mut Device<'_, '_>| {
                    let capture = storage.pool().capture_lock().ok()?;
                    (capture.suffix.durable() > before.durable).then_some(())
                };
                (self.dev.ticked(durable)).ok_or("the front block stays pending")?;
            }
            Step::Land => {
                if host.driver != Driver::LandDropped {
                    self.dev.land_waiting()?;
                }
                host.suffix.landed = Some(before.durable as i64);
            }
            Step::Lose | Step::Recover => return Err("a serving tenure takes neither".into()),
        }
        Ok(true)
    }

    /// Publishes the cut of the pass that the capture driver finished as the suffix driver's step.
    fn publish_cut(&mut self, host: &mut Host) -> Result<(), String> {
        let (proof, entries) = self.capture.finished().ok_or("complete without a proof")?;
        let entries = entries.to_vec();
        if Some(proof.cut()) != host.start_cut {
            return Err("the proof names another cut than the start sealed".into());
        }
        let cut = (proof, self.storage.capture_epoch());
        let written = self.driven(host, |suffix, world| {
            suffix.publish_cut(world, cut, entries.clone())
        })?;
        if read(&mut host.client).value().checkpoint != Some(written) {
            return Err("the record names another checkpoint than the stage".into());
        }
        host.published = (written, entries);
        Ok(())
    }

    /// Compares the storage, its log, the media, the store's record and the ghosts with the joint state `st`, which
    /// `step` produced, and names the driver and the first component that differs.
    fn agree(&self, host: &mut Host, st: &State<'_>, step: Option<Step>) -> Result<(), String> {
        let own = match step {
            Some(Step::Capture(step)) => Some(step),
            _ => None,
        };
        self.woken(host)?;
        let capture = self.capture.agree(st.capture, own);
        capture.map_err(|error| format!("capture: {error}"))?;
        if text(st.capture, "phase") == "capture" && !self.capture.side_stands(st.capture) {
            return Err("capture: side entry".into());
        }
        let suffix = self.observed(host, |suffix, world| suffix.agree(world, &st.suffix));
        suffix.map_err(|error| format!("suffix: {error}"))?;
        // The suffix comparison holds the units by the position that each removal gave; service reads the slot's own word.
        let durable = self.observed(host, |_, world| world.log().durable());
        let retired = self.capture.retired()?.into_iter();
        let held = retired.filter(|(_, position)| !reusable(0, *position, durable, false));
        if held.map(|(unit, _)| unit as u64).collect::<BTreeSet<_>>() != st.suffix.held {
            return Err("suffix: held units of the retired slots".into());
        }
        // The published entries, which the capture comparison held to the storage's slots, by the suffix model's names.
        let live = (0..SLOTS).filter_map(|slot| {
            let id = self.capture.published(slot)?;
            let (_, unit) = self.capture.entry(id)?;
            Some((*host.ids.get(&id)? as i64, slot as i64 + 1, unit))
        });
        let model = st.joint[format!("{SUFFIX}live")].as_array();
        let model = model.ok_or("suffix: live set")?.iter();
        let model = model.map(|r| (n(r, "id"), n(r, "key"), n(r, "unit")));
        if live.collect::<BTreeSet<_>>() != model.collect() {
            return Err("suffix: live set".into());
        }
        host.ghosts(st)
    }
}

impl Host {
    /// Compares what stands behind the loss, the media and the store's record, with the suffix model's state `st`. The
    /// model's phase is `lost`, since the caller dropped the tenure.
    fn lost(&mut self, st: &suffix::State) -> Result<(), String> {
        let kept = self.world(&mut Capture::default(), |suffix, world| {
            suffix.landed_units(world, st)?;
            suffix.stored(world, st)?;
            let lost = st.phase == "lost";
            lost.then_some(()).ok_or_else(|| "phase".to_owned())
        });
        kept.map_err(|error| format!("suffix: {error}"))
    }

    /// Loads the checkpoint that the stored record names, with the record's suffixes, from the media as the next tenure's
    /// reader does, and compares what the load gives with what the model's `recover` gives in the suffix model's state `st`.
    /// The load installs nothing. `storage` supplies the record layout and the metadata-prefix length used to locate payload
    /// extents. It returns whether the load is whole: with no damage, nothing withheld and every entry installable.
    fn recovered(
        &mut self,
        storage: &Storage<TestPlatform>,
        limits: LoadLimits,
        st: &suffix::State,
        model: &Recovered,
    ) -> Result<bool, String> {
        let record = *read(&mut self.client).value();
        let suffixes = match self.driver {
            Driver::SuffixUnread => &[],
            _ => record.ancestry.as_slice(),
        };
        // The low half of a session is twice its epoch, so the next activation's lies two past the lost tenure's.
        let reader = self.session + 2;
        let (chain, own) = st.suffixes();
        if own.session != reader {
            return Err("load: session".into());
        }
        // The load's source is the slot that the pass's publication staged, or the first one where the pass was lost, with
        // the entries that the capture driver gave it.
        let (slot, source) = &self.published;
        if record.checkpoint != Some(*slot) {
            return Err("load: named checkpoint".into());
        }
        let from = match self.driver {
            Driver::StaleSlot => self.first,
            _ => *slot,
        };
        let unit = |entry: &CaptureEntry| {
            let extent = ExtentLocator::from_bits(entry.extents[0]);
            device_byte(storage, extent)
        };
        if self.driver == Driver::PayloadLost {
            let last = unit(source.last().expect("an entry of the checkpoint"));
            self.media.borrow_mut()[last..last + IO_UNIT].fill(0);
        }
        let media = self.media.borrow();
        let image = &media[..self.prefix()];
        let load = |suffixes| {
            let named = (from, record.cut, suffixes);
            let slot = suffix::loaded(image, self.possible.layout(), named, reader, limits)?;
            match slot.load() {
                GuardedLoad::Warm(entries) => Ok((entries, slot)),
                GuardedLoad::Cold { .. } => Err("load: refused".to_owned()),
            }
        };
        let (held, base) = load(&[])?;
        if held != canonical(source.clone()) || base.damage.is_some() || base.slot_withheld != 0 {
            return Err("load: source".into());
        }
        let named = self.suffix.standing(&st.base).map(canonical);
        let based = named.as_ref() == Some(&held);
        let (entries, slot) = load(suffixes)?;
        let report = &slot.suffix;
        let superseded = report.superseded.checked_add(slot.slot_superseded);
        let whole = slot.damage.is_none() && slot.installable() && slot.slot_withheld == 0;
        let standing = self.suffix.standing(&model.recovered).map(canonical);
        // No load of a trace supersedes an entry, and each one it excludes is the checkpoint's, so the excluded entries are
        // those that the suffixes take out of the source.
        let gone = held.into_iter().filter(|entry| !entries.contains(entry));
        let gone: Vec<CaptureEntry> = gone.collect();
        let excluded = model.excluded_ids.iter();
        let excluded = excluded.map(|id| self.suffix.entry(*id).cloned());
        let excluded = excluded.collect::<Option<Vec<_>>>().map(canonical);
        // The stored suffixes, the last one certified up to the end that the reader reports: its one tail hole, or its
        // reserved end without one.
        let mut ended = suffixes.to_vec();
        if let Some(last) = ended.last_mut() {
            last.certified = report.tails.last().map_or(last.end, |hole| hole.lsn);
        }
        let tails: Vec<u64> = report.tails.iter().map(|hole| hole.lsn).collect();
        let hole = chain.last().filter(|last| last.certified < last.end);
        let hole = Vec::from_iter(hole.map(|last| last.certified));
        // The bind turn of each entry, which its fill's bytes were made from, by the suffix id of its INSERT.
        let written = model.recovered.iter().all(|m| {
            let bound = self.ids.iter().find(|(_, id)| **id == m.id);
            let Some((entry, (turn, _))) = self.suffix.entry(m.id).zip(bound) else {
                return false;
            };
            let extent = media.get(unit(entry)..).unwrap_or_default();
            capture::recorded(storage, (entry, *turn), reader, extent)
        });
        // An install binds an entry by the fingerprint and the destination that the reader hands it, not by its key. A
        // lookup over as many shards derives both from the key.
        let shards = [SLOTS; suffix::DESTINATIONS];
        let config = storage_config(SLOTS).validate().expect("a configuration");
        let index = index_config(&shards, (1, 1), 2).validate(&config);
        let index = index.expect("an index of enabled shards");
        let (hasher, _) = routing(suffix::DESTINATIONS);
        let placed = slot.shards.iter().enumerate().all(|(at, chunks)| {
            let mut placed = chunks.iter().flat_map(Chunk::captured);
            placed.all(|(entry, print)| {
                let route = hasher.route_unpaid(&entry.key, &index, Prefetch::NONE);
                route.is_some_and(|to| (to.fingerprint(), to.position()) == (print, at))
            })
        });
        let routed = placed && slot.shards.len() == suffix::DESTINATIONS;
        for (component, agrees) in [
            ("damage", whole != model.damage),
            ("conflict", (report.withheld != 0) == model.conflict),
            ("recovered entries", Some(entries) == standing),
            (
                "excluded",
                report.excluded == gone.len() as u64 && Some(gone) == excluded,
            ),
            (
                "superseded",
                superseded == Some(model.superseded_ids.len() as u64),
            ),
            ("dropped", report.dropped == model.dropped_ids.len() as u64),
            ("established end", ended == chain && tails == hole),
            ("record bytes", written),
            ("routing", routed),
        ] {
            if !agrees {
                return Err(format!("load: {component}"));
            }
        }
        drop(media);
        let kept = self.world(&mut Capture::default(), |suffix, world| {
            suffix.landed_units(world, st)?;
            suffix.named_checkpoint(world, st)?;
            // The load of the source above opened the slot, as the next tenure's reader.
            based
                .then_some(())
                .ok_or_else(|| "checkpoint entries".to_owned())
        });
        kept.map_err(|error| format!("suffix: {error}"))?;
        Ok(whole && report.withheld == 0)
    }
}

/// The event that the suffix model's half of the joint action `act` records. An action with no such half keeps `ahead`.
fn event<'e>(act: &'e str, ahead: &'e str) -> &'e str {
    match act {
        "bind" | "release" | "scan" => ahead,
        "publish" => "fill",
        "remove" => "evict",
        "refusedRemove" => "refusedRange",
        "start" => "startPass",
        "complete" => "publishPass",
        "blockDone" => "complete",
        own => own,
    }
}

/// Whether the joint state `st` is the one of turn `turn`, which `act` produced with the suffix model's event `ev`.
fn stepped(st: &State<'_>, turn: usize, act: &str, ev: &str) -> Result<(), String> {
    if st.joint["turn"] != turn {
        return Err("turn".into());
    }
    if text(st.joint, "act") != act {
        return Err(format!("the storage took {act}"));
    }
    match st.suffix.ev == ev {
        true => Ok(()),
        false => Err("suffix: event".into()),
    }
}

/// Replays `json`, the trace of a witness or an altered copy of it, under `driver`, and returns the action of each step.
///
/// # Errors
///
/// `fixture` and what is refused, for a trace whose text, record or models do not stand; else the first disagreement,
/// behind the index of its state.
fn replay(json: &str, driver: Driver) -> Result<Vec<String>, String> {
    let trace = pinned(json, &MODELS)?;
    let at = |i: usize| move |error: String| format!("state {i}: {error}");
    let recipe = trace["#meta"]["joins"]["recipe"].as_array().unwrap();
    let recipe: Vec<_> = (1..)
        .zip(recipe)
        .map(|(i, entry)| {
            let entry = entry.as_str().unwrap_or_default();
            let step = Step::parse(entry).ok_or_else(|| at(i)("recipe".into()))?;
            Ok((i, entry.split('(').next().unwrap_or_default(), step))
        })
        .collect::<Result<_, String>>()?;
    let storage = heap(&suffix::replay_layout());
    let limits = capture::limits(&storage);
    let (mut host, session) = Host::seeded(driver, limits)?;
    let buffers = arena_with(4, 9);
    let mut tenure = Some(Tenure::attached(&mut host, &storage, &buffers, session)?);
    let mut before = State::read(&trace, 0).map_err(at(0))?;
    stepped(&before, 0, "init", "init").map_err(at(0))?;
    let started = tenure.as_ref().unwrap();
    (started.agree(&mut host, &before, None)).map_err(at(0))?;
    let mut taken = Vec::new();
    for (i, name, step) in recipe {
        let after = State::read(&trace, i).map_err(at(i))?;
        let act = match (step, &mut tenure) {
            (Step::Lose, serving @ Some(_)) => {
                let lost = serving.take().expect("a serving tenure");
                lost.drained(&mut host, &before.suffix).map_err(at(i))?;
                name.to_owned()
            }
            (Step::Recover, None) => name.to_owned(),
            (_, None) => return Err(at(i)("no tenure serves".into())),
            (_, Some(tenure)) => {
                let states = (&before.suffix, &after.suffix);
                match tenure.act(&mut host, step, states).map_err(at(i))? {
                    true => name.to_owned(),
                    false => format!("refused{}{}", name[..1].to_uppercase(), &name[1..]),
                }
            }
        };
        stepped(&after, i, &act, event(&act, &before.suffix.ev)).map_err(at(i))?;
        let agreed = match (&tenure, step) {
            (Some(tenure), _) => tenure.agree(&mut host, &after, Some(step)),
            (None, _) if after.capture != before.capture => {
                Err("capture: the lost host's memory".into())
            }
            (None, Step::Recover) => suffix::state_under(&trace, i, SUFFIX)
                .and_then(|model| host.recovered(&storage, limits, &after.suffix, &model))
                .and_then(|_| host.ghosts(&after)),
            (None, _) => (host.lost(&after.suffix)).and_then(|()| host.ghosts(&after)),
        };
        agreed.map_err(at(i))?;
        taken.push(act);
        before = after;
    }
    if let Some(tenure) = &tenure {
        tenure
            .drained(&mut host, &before.suffix)
            .map_err(at(taken.len()))?;
    }
    Ok(taken)
}

/// Whether `witness` holds in joint state `i` of `trace`, by its definition in the projection's module.
fn holds(witness: &str, trace: &Value, i: usize) -> bool {
    let joint = &trace["states"][i];
    let own = |name: &str| &joint[format!("{SUFFIX}{name}")];
    let set = |value: &Value| value.as_array().unwrap().clone();
    // The suffix id of a saved entry. The model has no value for an entry that `idOf` lacks, so none holds a witness.
    let sid = |e: &Value| joint["idOf"][e["id"].to_string()].as_i64();
    let (capture, recovered) = (&joint[CAPTURE], set(own("recovered")));
    let (side, phase) = (set(&capture["side"]), text(capture, "phase"));
    let recovers = joint["act"] == "recover";
    let loads = |of: &dyn Fn(&Value, &Value) -> bool| {
        let saved = |e: &Value| recovered.iter().any(|r| of(e, r));
        recovers && phase == "done" && side.iter().any(saved)
    };
    match witness {
        "witnessSavedExcluded" => {
            let excluded = set(own("excludedIds"));
            let all = (side.iter()).all(|e| sid(e).is_some_and(|id| excluded.contains(&id.into())));
            recovers && phase == "done" && !side.is_empty() && all && !recovered.is_empty()
        }
        "witnessSavedKept" => {
            let paid = |r: &Value| own("payload")[r["unit"].to_string()] == r["id"];
            loads(&|e, r| sid(e) == Some(n(r, "id")) && paid(r))
        }
        "witnessReuseAfterDurable" => {
            loads(&|e, r| r["unit"] == e["unit"] && sid(e).is_some_and(|saved| saved != n(r, "id")))
        }
        "witnessLostMidPass" => {
            let mid_pass = phase == "capture" && capture["abandoned"] == false;
            recovers && mid_pass && !recovered.is_empty()
        }
        "witnessRefusedInPass" => *own("ev") == "refusedRange" && phase == "capture",
        _ => false,
    }
}

fn run(witness: &str) -> &'static Run {
    let run = RUNS.iter().find(|run| run.witness == witness);
    run.expect("a replayed witness")
}

/// Each committed trace agrees with the storage, its log, the media and the store's record at its initial state and after
/// each step, 82 together, and its witness holds at its last state and at no earlier one.
#[test]
fn committed_join_traces_replay() {
    let mut taken = BTreeMap::new();
    for run in &RUNS {
        let replayed = replay(run.json, Driver::Faithful);
        let acts = replayed.unwrap_or_else(|error| panic!("{}: {error}", run.witness));
        assert_eq!(acts.len(), run.steps, "{}", run.witness);
        let trace = pinned(run.json, &MODELS).unwrap();
        let recipe = trace["#meta"]["joins"]["recipe"].to_string();
        assert_eq!(digest(recipe.as_bytes()), run.recipe, "{}", run.witness);
        let first = (0..=run.steps).find(|&i| holds(run.witness, &trace, i));
        assert_eq!(first, Some(run.steps), "{}", run.witness);
        for act in acts {
            *taken.entry(act).or_insert(0) += 1;
        }
    }
    let taken: Vec<(&str, usize)> = taken.iter().map(|(act, count)| (&**act, *count)).collect();
    assert_eq!(taken, TAKEN);
}

/// A driver that departs from the table at one step disagrees at the state of that step, or at the later one that first
/// reads what the step left out. The faithful driver disagrees at the load where the code's own fold of the suffix
/// applies no removal.
#[test]
fn a_driver_that_departs_at_one_step_fails_at_a_named_state() {
    for (witness, driver, error) in [
        (
            "witnessLostMidPass",
            Driver::PublishBySuffix,
            "state 2: capture: slot 0",
        ),
        (
            "witnessReuseAfterDurable",
            Driver::CertifyUnadopted,
            "state 18: release returned no slot",
        ),
        (
            "witnessReuseAfterDurable",
            Driver::TickDropped,
            "state 18: release returned no slot",
        ),
        (
            "witnessSavedExcluded",
            Driver::LandDropped,
            "state 16: suffix: outstanding write",
        ),
        (
            "witnessSavedKept",
            Driver::PositionEarly,
            "state 10: the retired slot waits for another block",
        ),
        (
            "witnessRefusedInPass",
            Driver::PassReleased,
            "state 12: a refused removal released the pass",
        ),
        (
            "witnessSavedExcluded",
            Driver::SuffixUnread,
            "state 18: load: recovered entries",
        ),
        (
            "witnessSavedKept",
            Driver::StaleSlot,
            "state 16: load: source",
        ),
        (
            "witnessSavedKept",
            Driver::PayloadLost,
            "state 16: load: record bytes",
        ),
    ] {
        let failed = replay(run(witness).json, driver).unwrap_err();
        assert_eq!(failed, error, "{witness} under {driver:?}");
    }
    DELTA_REPLAY_PLANT.with(|plant| plant.set(Some(DeltaReplayPlant::NoExclusion)));
    let planted = replay(run("witnessSavedExcluded").json, Driver::Faithful);
    DELTA_REPLAY_PLANT.with(|plant| plant.set(None));
    assert_eq!(
        planted.unwrap_err(),
        "state 18: load: recovered entries",
        "a fold that applies no removal"
    );
}

/// One edit of a recorded state: the witness, the state, the variable and its other value, and the disagreement.
type Edit = (&'static str, usize, &'static str, Value, &'static str);

fn edited((witness, i, variable, value, _): &Edit) -> String {
    altered(run(witness).json, |trace| {
        let state = &mut trace["states"][i];
        let variable = match variable.split_once('.') {
            Some(("C", field)) => &mut state[CAPTURE][field],
            Some((_, name)) => &mut state[format!("{SUFFIX}{name}")],
            None => &mut state[*variable],
        };
        assert_ne!(variable, value, "the edit changes nothing");
        *variable = value.clone();
    })
}

fn set(members: &[i64]) -> Value {
    let members: Vec<Value> = members.iter().map(|&member| int(member)).collect();
    serde_json::json!({ "#set": members })
}

/// Each edit of one recorded variable, made alone, fails its trace at the state it changes, on the component that the
/// variable is compared by: each compared variable of either model, the projection's own four, and what stands behind a
/// loss and at a load.
#[test]
fn an_altered_joint_trace_fails_at_the_state_it_changes() {
    let (mid, kept, excluded) = (
        "witnessLostMidPass",
        "witnessSavedKept",
        "witnessSavedExcluded",
    );
    let (none, nothing) = (set(&[]), serde_json::json!([]));
    let rekeyed = serde_json::json!({ "#set": [
        { "slot": int(0), "key": int(1), "unit": int(1), "insert": int(0), "id": int(1) },
    ] });
    let another = serde_json::json!({ "#map": [[int(1), int(2)]] });
    // The entry that the refused removal of `witnessRefusedInPass` leaves live, in the place of the saved one.
    let unsaved = serde_json::json!({ "#set": [
        { "slot": int(1), "key": int(1), "unit": int(2), "insert": int(2), "id": int(3) },
    ] });
    // The entry that joint turn 5 binds under the capture model's turn 3, named by the joint turn.
    let renamed = serde_json::json!({ "#set": [
        { "slot": int(1), "key": int(1), "unit": int(2), "insert": int(0), "id": int(5) },
    ] });
    // The one stored suffix of `witnessSavedKept` as its load ends it, under the next tenure's session.
    let rechained = serde_json::json!([
        { "session": int(4), "start": int(0), "certified": int(2), "end": int(3) },
    ]);
    // The pending INSERT of state 3, which the driver sealed too and which is durable at state 11, where one REMOVE waits.
    let earlier: Value = serde_json::from_str(run(excluded).json).unwrap();
    let durable = earlier["states"][3][format!("{SUFFIX}pending")].clone();
    let rows: Vec<Edit> = vec![
        (excluded, 11, "S.pending", durable, "suffix: pending blocks"),
        (mid, 0, "C.ledgerFree", u64::MAX.into(), "capture: ledger"),
        (mid, 1, "C.bound", rekeyed, "capture: slot 0"),
        (mid, 5, "C.bound", renamed, "capture: slot 1"),
        (mid, 2, "C.live", none.clone(), "capture: slot 0"),
        (kept, 10, "C.retiring", none.clone(), "capture: slot 0"),
        (mid, 1, "C.free", set(&[0, 1, 2]), "capture: free units"),
        (mid, 1, "C.ledgerFree", int(4), "capture: ledger"),
        (mid, 1, "C.ledgerOwned", int(0), "capture: ledger"),
        // Units whose bytes a wrapped product reads as those of the storage's four.
        (
            mid,
            0,
            "C.ledgerFree",
            int((1 << 52) + 4),
            "capture: ledger",
        ),
        (mid, 2, "C.clock", int(2), "capture: insert clock"),
        (mid, 9, "C.t0", int(1), "capture: t0"),
        (mid, 9, "C.phase", "idle".into(), "capture: cursor"),
        (kept, 11, "C.cursor", int(0), "capture: cursor"),
        (kept, 11, "C.abandoned", true.into(), "capture: abandonment"),
        (kept, 12, "C.out", none.clone(), "capture: emitted entries"),
        (kept, 10, "C.side", none.clone(), "capture: side list"),
        (
            "witnessRefusedInPass",
            12,
            "C.side",
            unsaved,
            "capture: side entry",
        ),
        (
            kept,
            14,
            "C.checkpoint",
            none.clone(),
            "capture: checkpoint",
        ),
        (
            mid,
            10,
            "C.clock",
            int(3),
            "capture: the lost host's memory",
        ),
        (mid, 2, "S.nextId", int(3), "suffix: next id"),
        (mid, 1, "S.lsnHead", int(1), "suffix: head"),
        (mid, 4, "S.durable", int(0), "suffix: durable prefix"),
        (mid, 0, "S.start", int(1), "suffix: start"),
        (mid, 0, "S.certified", int(1), "suffix: certified end"),
        (mid, 0, "S.reserved", int(4), "suffix: reserved end"),
        (mid, 0, "S.capacity", int(5), "suffix: capacity"),
        (mid, 0, "S.session", int(4), "suffix: session"),
        (mid, 0, "S.session", u64::MAX.into(), "suffix: session"),
        (mid, 2, "S.live", none.clone(), "suffix: live set"),
        (mid, 2, "S.ev", "evict".into(), "suffix: event"),
        (mid, 5, "S.ev", "fill".into(), "suffix: event"),
        (mid, 2, "S.open", nothing.clone(), "suffix: open record"),
        (mid, 3, "S.pending", none.clone(), "suffix: pending blocks"),
        (kept, 10, "S.held", none.clone(), "suffix: held units"),
        (kept, 14, "S.cut", int(0), "suffix: stored cut"),
        (kept, 14, "S.named", false.into(), "suffix: stored name"),
        (
            kept,
            14,
            "S.base",
            none.clone(),
            "suffix: checkpoint entries",
        ),
        (mid, 9, "S.phase", "sealed".into(), "suffix: phase"),
        (mid, 10, "S.phase", "serving".into(), "suffix: phase"),
        (mid, 1, "turn", int(2), "turn"),
        (mid, 1, "act", "seal".into(), "the storage took bind"),
        (mid, 2, "idOf", another.clone(), "identity map"),
        (excluded, 17, "idOf", another.clone(), "identity map"),
        (excluded, 18, "idOf", another, "identity map"),
        (mid, 9, "startCut", int(1), "start cut"),
        (kept, 16, "S.session", int(2), "load: session"),
        (kept, 16, "S.cut", int(0), "suffix: stored cut"),
        (kept, 16, "S.named", false.into(), "suffix: stored name"),
        (
            kept,
            16,
            "S.base",
            none.clone(),
            "suffix: checkpoint entries",
        ),
        (
            excluded,
            18,
            "S.recovered",
            none.clone(),
            "load: recovered entries",
        ),
        (
            excluded,
            18,
            "S.excludedIds",
            none.clone(),
            "load: excluded",
        ),
        (
            excluded,
            18,
            "S.supersededIds",
            set(&[1]),
            "load: superseded",
        ),
        (
            "witnessReuseAfterDurable",
            25,
            "S.excludedIds",
            set(&[2]),
            "load: excluded",
        ),
        (excluded, 18, "S.droppedIds", set(&[1]), "load: dropped"),
        (excluded, 18, "S.damage", true.into(), "load: damage"),
        (kept, 16, "S.conflict", true.into(), "load: conflict"),
        (kept, 16, "S.chain", rechained, "load: established end"),
        (
            excluded,
            18,
            "S.chain",
            nothing.clone(),
            "load: established end",
        ),
    ];
    for row in &rows {
        let (witness, i, variable, _, component) = row;
        let failed = replay(&edited(row), Driver::Faithful).unwrap_err();
        assert_eq!(
            failed,
            format!("state {i}: {component}"),
            "{witness}: {variable}"
        );
    }
}

/// A saved entry renamed to an id that `idOf` lacks has no suffix id, so no recovered entry shows the reuse of its unit
/// under another one: the trace, renamed behind the last comparison of its side list, replays and holds its witness at no
/// state.
#[test]
fn a_saved_entry_that_the_identity_map_lacks_holds_no_witness() {
    let run = run("witnessReuseAfterDurable");
    let unnamed = altered(run.json, |trace| {
        for state in &mut trace["states"].as_array_mut().unwrap()[23..] {
            state[CAPTURE]["side"]["#set"][0]["id"] = int(99);
        }
    });
    let taken = replay(&unnamed, Driver::Faithful).unwrap();
    assert_eq!(taken.len(), run.steps);
    let trace = pinned(&unnamed, &MODELS).unwrap();
    let held = (0..=run.steps).find(|&i| holds(run.witness, &trace, i));
    assert_eq!(held, None);
}

/// An edit of a region unit alone, which hides a block that landed and leaves the durable prefix and what a load gives as
/// they stand, fails at its state: while the tenure serves, at its loss and at the load.
#[test]
fn a_region_unit_that_the_medium_does_not_hold_fails_at_its_state() {
    let region = format!("{SUFFIX}region");
    for (witness, hidden, i, error) in [
        ("witnessLostMidPass", 3, 4, "state 4: suffix: region unit 0"),
        (
            "witnessSavedExcluded",
            15,
            17,
            "state 17: suffix: region unit 2",
        ),
        (
            "witnessSavedExcluded",
            15,
            18,
            "state 18: suffix: region unit 2",
        ),
    ] {
        let landed = altered(run(witness).json, |trace| {
            let ahead = trace["states"][hidden][&region].clone();
            trace["states"][i][&region] = ahead;
        });
        assert_eq!(replay(&landed, Driver::Faithful).unwrap_err(), error);
    }
}

/// The hand chooses the entry of an eviction, and it takes slot 0 first: a recipe that removes slot 1 there fails at the
/// removal, by the slot the hand took.
#[test]
fn a_removal_of_another_slot_than_the_hand_takes_fails_at_the_removal() {
    let other = altered(run("witnessSavedKept").json, |trace| {
        trace["#meta"]["joins"]["recipe"][9] = "remove(1)".into();
    });
    let failed = replay(&other, Driver::Faithful).unwrap_err();
    assert_eq!(failed, "state 10: the hand took slot 0");
}

/// A trace of another text of any of the three model files, of another count of steps or of another recipe is refused.
#[test]
fn a_joint_trace_of_another_model_text_step_count_or_recipe_is_refused() {
    let json = run("witnessLostMidPass").json;
    let refused = |edit: &dyn Fn(&mut Value)| {
        let altered = altered(json, |trace| edit(&mut trace["#meta"]["joins"]));
        replay(&altered, Driver::Faithful).unwrap_err()
    };
    for (member, error) in [
        ("model_sha256", "fixture model digest"),
        ("capture_sha256", "fixture capture_sha256"),
        ("suffix_sha256", "fixture suffix_sha256"),
    ] {
        let other = digest(b"another text");
        assert_eq!(
            refused(&|record| record[member] = other.clone().into()),
            error
        );
    }
    assert_eq!(
        refused(&|record| record["steps"] = 10.into()),
        "fixture steps"
    );
    for entry in [
        "crash",
        "load",
        "bind(3, 1)",
        "bind(2, 1)",
        "bind(0, 3)",
        "bind(1,, 2)",
        "publish(2)",
        "seal(0)",
        "",
    ] {
        let failed = refused(&|record| record["recipe"][2] = entry.into());
        assert_eq!(failed, "state 3: recipe", "{entry}");
    }
    let failed = refused(&|record| record["recipe"][9] = "scan".into());
    assert_eq!(failed, "state 10: the storage took scan");
}

/// Has the trace writer `tool` make the traces of `runs` again with Quint, under `args` and in a scratch directory named for
/// `family`, holds each to its committed bytes, and replays it by `replay`, which returns the action of each step.
fn regenerated(
    runs: &[Run],
    (family, tool, args): (&str, &str, &[&str]),
    replay: impl Fn(&str) -> Result<Vec<String>, String>,
) {
    use crate::bind::fixture::ReplayScratch;

    let traces = ReplayScratch::tool(family, tool, args);
    let declared = runs.iter().map(|run| run.witness.to_owned()).collect();
    assert_eq!(
        crate::replay_trace::written(traces.path()),
        declared,
        "regenerated trace names differ from the declaration"
    );
    let mut steps = 0;
    for run in runs {
        let generated = traces.trace(run.witness);
        assert!(
            generated == run.json,
            "{}: the committed trace differs from the model's",
            run.witness
        );
        let taken = replay(&generated);
        let taken = taken.unwrap_or_else(|error| panic!("{}: {error}", run.witness));
        steps += taken.len();
    }
    println!(
        "core replay: traces={} actions={steps} agreement=all",
        runs.len()
    );
}

/// Quint makes each witness's trace again; the committed fixture must equal it byte for byte, so the workspace replay of
/// the committed fixtures replays the models' traces.
#[test]
#[ignore = "generated join traces; the quint lane runs it with Quint on PATH"]
fn generated_join_traces_replay() {
    let tool = ("join", "joins_fixtures", &["--timeout", "0"][..]);
    regenerated(&RUNS, tool, |json| replay(json, Driver::Faithful));
}
