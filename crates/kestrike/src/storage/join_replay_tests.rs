//! Replays the committed traces of one projection of the joins, `captureSuffix` of `quint/joins.qnt`, against one
//! storage: its capture pass, its suffix log and the store's record, driven through the capture model's and the suffix
//! model's drivers together.
//!
//! Each trace under `join_replay_fixtures` is one directed run, from the initial state to the first state at which its
//! witness holds: five runs, 82 steps together. The storage is the capture replay's, three slots over four payload
//! units. A volume over a simulated device holds it, under a layout whose prefix ends in four delta blocks. The media and
//! the store double outlive the storage at a `lose`.
//!
//! # The driver
//!
//! One production call serves a step that both models take, made by the capture driver. The suffix driver observes the
//! record or the cut that this call left in the log.
//!
//! | Joint step | Calls |
//! | --- | --- |
//! | `bind(slot, unit)` | the claim cursor pointed at `slot`, a reservation, and its record streamed through the volume |
//! | `publish(slot)` | the publication of the slot's fill, which appends the INSERT |
//! | `start` | a capture start, which seals the cut |
//! | `remove(slot)` | one eviction step, whose victim must be `slot`'s entry and which appends the REMOVE |
//! | `release(slot)` | one certification of the slots, then service until a retired slot returns, which must be `slot` |
//! | `scan` | one slot through `capture_next` |
//! | `complete` | the pass's proof and finish, then the stage and the publication of its cut in the store's record |
//! | `seal` | the open block sealed |
//! | `blockDone` | the volume's ticks until the durable prefix passes the front block |
//! | `certify` | the certified end written to the store's record, then read back and handed to the volume |
//! | `extend` | the reserved end moved one block in the store's record, then in the log |
//! | `land` | the device's execution of the front block's write, whose completion is never posted |
//! | `lose` | the volume and the storage's drivers dropped |
//! | `recover` | a load of the named checkpoint and the record's suffixes from the media, which installs nothing |
//!
//! `idOf` and `startCut`, the projection's own maps between the models, stand against the id that the suffix driver gave
//! each publication and against the cut that the start sealed.
//!
//! # What is not reached
//!
//! No owner and no owner thread run, and no takeover fences the lost tenure. No trace abandons a pass, installs a load or
//! takes a step behind one. The model lets a removed entry's unit return without a `certify`, where the storage waits
//! for the certified end.

macro_rules! unit_test {
    ($($test:tt)*) => { $crate::library_unit_test! { $($test)* } };
}

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::Ordering;

use serde_json::Value;

use super::capture_replay_tests::{self as capture, SLOTS, digest, int, parsed};
use super::checkpoint::tests::{SESSION, open_suffix_under_refused_bounds, read};
use super::checkpoint::{PossiblyNamed, SuffixBounds, certain_end};
use super::device::BufferArena;
use super::device::sim::{Media, media};
use super::keyops_replay_tests::{altered, text};
use super::publish_tests::{PAGE, index_config, storage_config, storage_from};
use super::recovery::checkpoint_tests::canonical;
use super::recovery::suffix::sealed_cut;
use super::recovery::{Capture, CaptureEntry, GuardedLoad, LSN_SHIFT, LoadLimits};
use super::store::Client;
use super::store::sim::{MemLog, Shared};
use super::suffix_replay_tests::{self as suffix, Mutation};
use super::test_platform::TestPlatform;
use super::volume_fixture::{Device, MEDIA, arena_with};
use super::{IO_UNIT, ServingAuthority, Session, Storage};
use crate::failover::records::{FIRST_SLOT_UNIT, Layout, NamedCheckpoint};
use crate::failover::retire::Target;
use crate::index::IndexConfig;

/// One witness of the projection: its committed trace and the steps the trace records.
struct Run {
    witness: &'static str,
    json: &'static str,
    steps: usize,
}

macro_rules! runs {
    ($($witness:literal: $steps:literal;)*) => {
        [$(Run {
            witness: $witness,
            json: include_str!(concat!("join_replay_fixtures/", $witness, ".itf.json")),
            steps: $steps,
        }),*]
    };
}

static RUNS: [Run; 5] = runs![
    "witnessSavedExcluded": 18;
    "witnessSavedKept": 16;
    "witnessReuseAfterDurable": 25;
    "witnessLostMidPass": 11;
    "witnessRefusedInPass": 12;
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
    /// The suffix driver lands the block of a `blockDone` and acknowledges it to the log, and the volume makes no tick.
    TickDropped,
    /// A `land` makes no call.
    LandDropped,
    /// The load of a `recover` reads the named checkpoint and no suffix.
    SuffixUnread,
    /// The load of a `recover` reads the slot that the record named ahead of the pass's publication.
    StaleSlot,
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
    /// The step a recipe entry names, as `bind(0, 1)`, `publish(0)` or `seal`.
    fn parse(entry: &str) -> Option<Self> {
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
            _ => Self::Capture(capture::Step::parse(entry)?),
        })
    }
}

/// The trace with its ITF values plain, once its record names the digest of each of [`MODELS`] and a step for each state
/// behind the first.
fn pinned(json: &str) -> Result<Value, String> {
    let [(_, joins), sources @ ..] = MODELS;
    let trace = parsed(json, "joins", joins)?;
    for (member, source) in sources {
        if trace["#meta"]["joins"][member] != digest(source) {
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
    chain: Vec<suffix::Earlier>,
}

/// What outlives the tenure: the store's client and the possibly named set, the media, the suffix driver and what stands
/// for the joint ghosts.
struct Host {
    driver: Driver,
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
    fn seeded(driver: Driver, limits: LoadLimits) -> (Self, Session) {
        let (_, client, held, session) = suffix::activated(SESSION);
        let layout = suffix::replay_layout();
        let named = held.value().checkpoint;
        let first = named.expect("the seeded record names one");
        let image = suffix::empty_image(&layout, first);
        let (media, slots) = (media(MEDIA), FIRST_SLOT_UNIT as usize * IO_UNIT);
        media.borrow_mut()[slots..image.len()].copy_from_slice(&image[slots..]);
        let host = Self {
            driver,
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
        (host, session)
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
    let storage = storage_from(&config, &index, TestPlatform::heap(PAGE));
    storage.platform.ticks(&[Some(1)]);
    storage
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

    /// Runs `f` over the suffix driver and its world, whose capture is the storage's. The volume's tick then finds the
    /// log's due time as each log call of the storage itself leaves it.
    fn world<T>(
        &self,
        host: &mut Host,
        f: impl FnOnce(&mut suffix::Replay, &mut suffix::World<'_>) -> T,
    ) -> T {
        let pool = self.storage.pool();
        let mut capture = pool.capture_lock().expect("no other holder");
        let done = host.world(&mut capture, f);
        pool.suffix_wake(&capture.suffix);
        done
    }

    /// Publishes the entry bound to `slot`. The storage appends the INSERT, which the suffix driver observes.
    fn publish(
        &mut self,
        host: &mut Host,
        slot: usize,
        (before, after): (&State<'_>, &State<'_>),
    ) -> Result<(), String> {
        let bound = self.capture.bound(slot).ok_or("publish without an owner")?;
        let swapped = host.driver == Driver::PublishBySuffix;
        if !swapped {
            let step = capture::Step::Publish(slot);
            self.capture
                .act_attached(&mut self.dev, step, after.capture)?;
        }
        let (entry, unit) = self.capture.entry(bound).ok_or("publish of no entry")?;
        let insert = Mutation::insert(slot as u8 + 1, unit as u64, before.suffix.next_id);
        host.suffix.name((insert.id, insert.unit), entry.clone());
        host.ids.insert(bound, insert.id);
        if swapped {
            let states = (&before.suffix, &after.suffix);
            return self.world(host, |suffix, world| suffix.append(world, insert, states));
        }
        host.suffix
            .observe(insert, before.suffix.lsn_head << LSN_SHIFT);
        Ok(())
    }

    /// Evicts the entry of `slot`. The storage appends the REMOVE, which the suffix driver observes, or the log refuses it
    /// and stands as it stood.
    fn remove(&mut self, host: &mut Host, slot: usize, after: &State<'_>) -> Result<bool, String> {
        let live = self
            .capture
            .published(slot)
            .ok_or("remove without a member")?;
        let (_, unit) = self.capture.entry(live).ok_or("remove of no entry")?;
        let own = *host.ids.get(&live).ok_or("remove of no INSERT")?;
        let printed = |host: &mut Host| self.world(host, |_, world| format!("{:?}", world.log()));
        let ahead = printed(host);
        let step = capture::Step::Remove(slot);
        let taken = self
            .capture
            .act_attached(&mut self.dev, step, after.capture)?;
        if !taken {
            let printed = self.world(host, |_, world| format!("{:?}", world.log()));
            return match printed == ahead {
                true => Ok(false),
                false => Err("a refused removal changed the log".into()),
            };
        }
        let tail = self.storage.pool().suffix_tail.load(Ordering::Acquire);
        let position = tail
            .checked_sub(1)
            .ok_or("remove with no recorded position")?;
        let removal = Mutation::removal(slot as u8 + 1, unit as u64, own);
        host.suffix.observe(removal, position);
        Ok(true)
    }

    /// Runs `step`, which takes the joint state `before` to `after`, and returns whether the storage took it.
    fn act(
        &mut self,
        host: &mut Host,
        step: Step,
        (before, after): (&State<'_>, &State<'_>),
    ) -> Result<bool, String> {
        let (storage, states) = (self.storage, (&before.suffix, &after.suffix));
        match step {
            Step::Capture(capture::Step::Publish(slot)) => {
                self.publish(host, slot, (before, after))?;
            }
            Step::Capture(capture::Step::Remove(slot)) => return self.remove(host, slot, after),
            Step::Capture(step) => {
                self.capture
                    .act_attached(&mut self.dev, step, after.capture)?;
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
                self.world(host, |suffix, world| {
                    suffix.act(world, suffix::Step::Seal, states)
                })?;
            }
            Step::Extend => {
                self.world(host, |suffix, world| {
                    suffix.act(world, suffix::Step::Extend, states)
                })?;
            }
            Step::Certify => {
                self.world(host, |suffix, world| {
                    suffix.act(world, suffix::Step::Certify, states)
                })?;
                if host.driver != Driver::CertifyUnadopted {
                    let record = read(&mut host.client);
                    self.dev
                        .volume
                        .certify_to(certain_end(record.value(), host.session));
                }
            }
            Step::BlockDone if host.driver == Driver::TickDropped => {
                let done = suffix::Step::Complete(before.suffix.durable as i64);
                self.world(host, |suffix, world| suffix.act(world, done, states))?;
            }
            Step::BlockDone => {
                let durable = |_: &mut Device<'_, '_>| {
                    let durable = storage.with_suffix(|log| log.durable()).ok()?;
                    (durable > before.suffix.durable).then_some(())
                };
                (self.dev.ticked(durable)).ok_or("the front block stays pending")?;
            }
            Step::Land => {
                if host.driver != Driver::LandDropped {
                    self.dev.land_waiting()?;
                }
                host.suffix.landed = Some(before.suffix.durable as i64);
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
        self.world(host, |suffix, world| {
            suffix.publish_cut(world, cut, entries.clone())
        })?;
        let named = read(&mut host.client).value().checkpoint;
        let named = named.filter(|named| named.capture == proof.counter());
        host.published = (named.ok_or("the record names another capture")?, entries);
        Ok(())
    }

    /// Compares the storage, its log, the media, the store's record and the ghosts with the joint state `st`, which
    /// `step` produced, and names the driver and the first component that differs.
    fn agree(&self, host: &mut Host, st: &State<'_>, step: Option<Step>) -> Result<(), String> {
        let own = match step {
            Some(Step::Capture(step)) => Some(step),
            _ => None,
        };
        let capture = self.capture.agree(st.capture, own);
        capture.map_err(|error| format!("capture: {error}"))?;
        let suffix = self.world(host, |suffix, world| suffix.agree(world, &st.suffix));
        suffix.map_err(|error| format!("suffix: {error}"))?;
        host.ghosts(st)
    }
}

impl Host {
    /// Compares what stands behind the loss, the media, the store's record and the ghosts, with the joint state `st`.
    fn lost(&mut self, st: &State<'_>) -> Result<(), String> {
        let kept = self.world(&mut Capture::default(), |suffix, world| {
            suffix.landed_units(world, &st.suffix)?;
            suffix.stored(world, &st.suffix)
        });
        kept.map_err(|error| format!("suffix: {error}"))?;
        self.ghosts(st)
    }

    /// Loads the checkpoint that the stored record names, with the record's suffixes, from the media, and compares what
    /// the load gives with what the model's `recover` gives in the joint state `st`. The load installs nothing.
    fn recovered(
        &mut self,
        limits: LoadLimits,
        st: &State<'_>,
        model: &Recovered,
    ) -> Result<(), String> {
        let record = *read(&mut self.client).value();
        let suffixes = match self.driver {
            Driver::SuffixUnread => &[],
            _ => record.ancestry.as_slice(),
        };
        let named = match self.driver {
            Driver::StaleSlot => Some(self.first),
            _ => record.checkpoint,
        };
        let named = named.ok_or("no named checkpoint")?;
        let media = self.media.borrow();
        let image = &media[..self.prefix()];
        let load = |suffixes| {
            let named = (named, record.cut, suffixes);
            let slot = suffix::loaded(image, self.possible.layout(), named, self.session, limits)?;
            match slot.load() {
                GuardedLoad::Warm(entries) => Ok((canonical(entries), slot)),
                GuardedLoad::Cold { .. } => Err("load: refused".to_owned()),
            }
        };
        // The load's source is the slot that the pass's publication staged, or the first one where the pass was lost, with
        // the entries that the capture driver gave it.
        let (slot, source) = &self.published;
        if named != *slot || load(&[])?.0 != canonical(source.clone()) {
            return Err("load: source".into());
        }
        let (entries, slot) = load(suffixes)?;
        let report = &slot.suffix;
        let superseded = report.superseded + slot.slot_superseded;
        let withheld = report.withheld + slot.slot_withheld;
        let whole = slot.damage.is_none() && slot.installable() && withheld == 0;
        let standing = self.suffix.standing(&model.recovered).map(canonical);
        // The end that the load establishes for the last suffix: its first hole, or its reserved end without one.
        let end = report.tails.last().map(|hole| hole.lsn);
        let end = end.or(suffixes.last().map(|suffix| suffix.end));
        for (component, agrees) in [
            ("damage", whole != model.damage),
            ("recovered entries", Some(entries) == standing),
            (
                "excluded",
                report.excluded == model.excluded_ids.len() as u64,
            ),
            (
                "superseded",
                superseded == model.superseded_ids.len() as u64,
            ),
            ("dropped", report.dropped == model.dropped_ids.len() as u64),
            (
                "established end",
                end == model.chain.last().map(|own| own.certified),
            ),
        ] {
            if !agrees {
                return Err(format!("load: {component}"));
            }
        }
        drop(media);
        let region = self.world(&mut Capture::default(), |suffix, world| {
            suffix.landed_units(world, &st.suffix)
        });
        region.map_err(|error| format!("suffix: {error}"))?;
        self.ghosts(st)
    }
}

/// Whether the joint state `st` is the one of turn `turn`, which `act` produced.
fn stepped(st: &State<'_>, turn: usize, act: &str) -> Result<(), String> {
    match (st.joint["turn"] == turn, text(st.joint, "act") == act) {
        (true, true) => Ok(()),
        (false, _) => Err("turn".into()),
        _ => Err(format!("the storage took {act}")),
    }
}

/// Replays `json`, the trace of a witness or an altered copy of it, under `driver`, and returns the action of each step.
///
/// # Errors
///
/// `fixture` and what is refused, for a trace whose text, record or models do not stand; else the first disagreement,
/// behind the index of its state.
fn replay(json: &str, driver: Driver) -> Result<Vec<String>, String> {
    let trace = pinned(json)?;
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
    let (mut host, session) = Host::seeded(driver, limits);
    let buffers = arena_with(4, 9);
    let mut tenure = Some(Tenure::attached(&mut host, &storage, &buffers, session)?);
    let mut before = State::read(&trace, 0).map_err(at(0))?;
    stepped(&before, 0, "init").map_err(at(0))?;
    let started = tenure.as_ref().unwrap();
    (started.agree(&mut host, &before, None)).map_err(at(0))?;
    let mut taken = Vec::new();
    for (i, name, step) in recipe {
        let after = State::read(&trace, i).map_err(at(i))?;
        let act = match (step, &mut tenure) {
            (Step::Lose, serving @ Some(_)) => {
                *serving = None;
                name.to_owned()
            }
            (Step::Recover, None) => name.to_owned(),
            (_, None) => return Err(at(i)("no tenure serves".into())),
            (_, Some(tenure)) => {
                let states = (&before, &after);
                match tenure.act(&mut host, step, states).map_err(at(i))? {
                    true => name.to_owned(),
                    false => format!("refused{}{}", name[..1].to_uppercase(), &name[1..]),
                }
            }
        };
        stepped(&after, i, &act).map_err(at(i))?;
        let agreed = match (&tenure, step) {
            (Some(tenure), _) => tenure.agree(&mut host, &after, Some(step)),
            (None, _) if after.capture != before.capture => {
                Err("capture: the lost host's memory".into())
            }
            (None, Step::Recover) => suffix::state_under(&trace, i, SUFFIX)
                .and_then(|model| host.recovered(limits, &after, &model)),
            (None, _) => host.lost(&after),
        };
        agreed.map_err(at(i))?;
        taken.push(act);
        before = after;
    }
    Ok(taken)
}

/// Whether `witness` holds in joint state `i` of `trace`, by its definition in the projection's module.
fn holds(witness: &str, trace: &Value, i: usize) -> bool {
    let joint = &trace["states"][i];
    let own = |name: &str| &joint[format!("{SUFFIX}{name}")];
    let set = |value: &Value| value.as_array().unwrap().clone();
    let sid = |e: &Value| joint["idOf"][e["id"].to_string()].clone();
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
            let all = side.iter().all(|e| excluded.contains(&sid(e)));
            recovers && phase == "done" && !side.is_empty() && all && !recovered.is_empty()
        }
        "witnessSavedKept" => {
            loads(&|e, r| r["id"] == sid(e) && own("payload")[r["unit"].to_string()] == r["id"])
        }
        "witnessReuseAfterDurable" => loads(&|e, r| r["unit"] == e["unit"] && r["id"] != sid(e)),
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
        let trace = pinned(run.json).unwrap();
        let first = (0..=run.steps).find(|&i| holds(run.witness, &trace, i));
        assert_eq!(first, Some(run.steps), "{}", run.witness);
        for act in acts {
            *taken.entry(act).or_insert(0) += 1;
        }
    }
    let taken: Vec<(&str, usize)> = taken.iter().map(|(act, count)| (&**act, *count)).collect();
    assert_eq!(taken, TAKEN);
    println!(
        "core replay: traces={} actions={} agreement=all",
        RUNS.len(),
        taken.iter().map(|(_, count)| count).sum::<usize>()
    );
}

/// A driver that departs from the table at one step disagrees at the state of that step, or at the later one that first
/// reads what the step left out.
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
            "witnessSavedExcluded",
            Driver::SuffixUnread,
            "state 18: load: recovered entries",
        ),
        (
            "witnessSavedKept",
            Driver::StaleSlot,
            "state 16: load: source",
        ),
    ] {
        let failed = replay(run(witness).json, driver).unwrap_err();
        assert_eq!(failed, error, "{witness} under {driver:?}");
    }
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
    let rows: Vec<Edit> = vec![
        (mid, 1, "C.bound", rekeyed, "capture: slot 0"),
        (mid, 2, "C.live", none.clone(), "capture: slot 0"),
        (kept, 10, "C.retiring", none.clone(), "capture: slot 0"),
        (mid, 1, "C.free", set(&[0, 1, 2]), "capture: free units"),
        (mid, 1, "C.ledgerFree", int(4), "capture: ledger"),
        (mid, 1, "C.ledgerOwned", int(0), "capture: ledger"),
        (mid, 2, "C.clock", int(2), "capture: insert clock"),
        (mid, 9, "C.t0", int(1), "capture: t0"),
        (mid, 9, "C.phase", "idle".into(), "capture: cursor"),
        (kept, 11, "C.cursor", int(0), "capture: cursor"),
        (kept, 11, "C.abandoned", true.into(), "capture: abandonment"),
        (kept, 12, "C.out", none.clone(), "capture: emitted entries"),
        (kept, 10, "C.side", none.clone(), "capture: side list"),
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
        (
            mid,
            2,
            "idOf",
            serde_json::json!({ "#map": [[int(1), int(2)]] }),
            "identity map",
        ),
        (mid, 9, "startCut", int(1), "start cut"),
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
        (excluded, 18, "S.droppedIds", set(&[1]), "load: dropped"),
        (excluded, 18, "S.damage", true.into(), "load: damage"),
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

/// A block of the region, which an edit of one unit alone changes.
#[test]
fn a_region_unit_that_the_medium_does_not_hold_fails_at_its_state() {
    let landed = altered(run("witnessLostMidPass").json, |trace| {
        let ahead = trace["states"][3][format!("{SUFFIX}region")].clone();
        trace["states"][4][format!("{SUFFIX}region")] = ahead;
    });
    let failed = replay(&landed, Driver::Faithful).unwrap_err();
    assert_eq!(failed, "state 4: suffix: region unit 0");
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
    for entry in ["crash", "load", "bind(3, 1)", "seal(0)", ""] {
        let failed = refused(&|record| record["recipe"][2] = entry.into());
        assert_eq!(failed, "state 3: recipe", "{entry}");
    }
    let failed = refused(&|record| record["recipe"][9] = "scan".into());
    assert_eq!(failed, "state 10: the storage took scan");
}

/// Quint makes each witness's trace again; the committed fixture must equal it byte for byte, so the workspace replay of
/// the committed fixtures replays the models' traces.
#[test]
#[ignore = "generated join traces; the quint lane runs it with Quint on PATH"]
fn generated_join_traces_replay() {
    use crate::bind::fixture::ReplayScratch;

    let traces = ReplayScratch::tool("join", "joins_fixtures", &[]);
    let mut steps = 0;
    for run in &RUNS {
        let generated = traces.trace(run.witness);
        assert!(
            generated == run.json,
            "{}: the committed trace differs from the model's",
            run.witness
        );
        let taken = replay(&generated, Driver::Faithful);
        let taken = taken.unwrap_or_else(|error| panic!("{}: {error}", run.witness));
        steps += taken.len();
    }
    println!(
        "core replay: traces={} actions={steps} agreement=all",
        RUNS.len()
    );
}
