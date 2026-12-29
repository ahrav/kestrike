//! Replays three directed behaviors of the recovery model `tla/Recovery.tla` against the storage's recovery: two heap
//! storages, one a tenure, over one simulated medium.
//!
//! Each file under `recovery_replay_fixtures` holds one behavior as TLC printed it, with its recipe, its step count
//! and the SHA-256 of the model's text. The section "Replay against the storage's recovery" of `tla/README.md` holds
//! the directed module that gives the three behaviors and the two places where the code and the model part.
//!
//! # The driver
//!
//! | Model step | Calls |
//! | --- | --- |
//! | `Fill(l, u)` | a fill's begin and reservation under label `l`'s key, its whole payload received, its write commands held at the device |
//! | `Land(w)` | the commands released, then device steps until the fill is ready |
//! | `Publish(r)` | the fill's publication, then a capture pass and its checkpoint, written |
//! | `Crash` | the volume and its storage dropped; the control half of the simulated device outlives them |
//! | `OldLand(w)` | the dead tenure's commands of `w` released, then a device tick that takes them |
//! | `OldDrop(w)` | none |
//! | `Replay` | the warm attach up to its loaded stage and `begin_replay`, where no earlier step made them, then the advance by one feed position |
//! | `Recover` | the same attach where no `Replay` made it, then `complete_replay` |
//! | `Reuse(u)` | one reservation, kept to the end |
//!
//! Behind a recovery the driver ends the storage's hold on fills by hand, once, ahead of the first reservation, which
//! the storage refuses until then, and opens no suffix log. In production the open of the tenure's suffix log ends that
//! hold where the load read every data unit of its slot, as each load here does. The model has no such step, and the
//! replay shows nothing of when an owner opens.
//!
//! # What is compared
//!
//! A label is a key; a generation is the identity its fill took, the allocation and the tenure's session; a unit is the
//! extent that the first reservation named for it took. After each step, and at the initial state, each of these equals
//! the model's value, read from the storage, the volume, the medium or the control half of the simulated device:
//!
//! - the binding of each label, as a granted lease and the identity it names (`vol.index`);
//! - the open fills that are not ready (`vol.queue`), the applied feed position (`vol.replayed`) and the
//!   reservations the recovered tenure holds (`vol.reused`);
//! - the record header on each unit's extent (`per.media`), a unit that no reservation has named standing for an empty one;
//! - the entries of the last written checkpoint, read from its slot on the medium, and ahead of the first one that none
//!   is named (`per.roots`);
//! - the write commands of the dead tenure that the device holds (`old.q`). The device keeps the write that `OldDrop`
//!   takes out of the model's queue, so from that step on it holds that write beside the model's;
//! - the phase (`done`): `running` while the first tenure is live; `crashed` with no volume attached or a second tenure
//!   below live; `Recovered` and `Withheld` with the second tenure live, with and without a granted label.
//!
//! With no volume attached the driver reads the medium and the control half alone, and takes no binding, no open fill,
//! no reservation and feed position 0. An open fill goes by the write that its `Fill` step named, and the checkpoint is
//! read at the slot that its `Publish` staged.
//!
//! The issuer's last generation, the ghost map of issued generations, the late-landing flag, the feed with its floor,
//! the exclusions, their observation and the protected extents are not compared.
//!
//! # What is not reached
//!
//! No behavior ends `Withheld`, publishes twice, dies behind a recovery, or loads a checkpoint that omits an entry, has
//! a damaged slot or stands ahead of a suffix with records. None takes a `Recover` below the floor or a `Reuse` beside
//! a write of the model's old queue. The section of `tla/README.md` names the eleven actions left out, and the record
//! `recovery-trace-correspondence` of `verification/obligations.json` what holds these parts.
//!
//! # Threads
//!
//! The recovery helpers' jobs run on the test's thread, and each loop of the driver takes a bounded count of device
//! steps. The warm load runs its busy shares on scoped workers that it joins inside a step: their schedule is the
//! host's, and a worker that the host refuses to start ends the load `MetadataFailed`.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::Ordering;

use serde::Deserialize;
use serde::de::IgnoredAny;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::allocation::ExtentReservation;
use super::checkpoint::tests::{load_limits, whole_entries};
use super::device::sim::{Media, SimControl, media};
use super::device::{BufferArena, CommandToken};
use super::extent::ExtentLocator;
use super::keyops_replay_tests::altered;
use super::lookup::LookupError;
use super::lookup_tests::lookup;
use super::owner_fixture::{captured_writes_from, writes_logged_from};
use super::publication_tests::{DEADLINE, reserved};
use super::publish_tests::{TRIES, budget, key};
use super::record::{Crc32c, RecordIdentity, ValidRecordConfig, claim_header};
use super::recovery::delta::identity_of;
use super::recovery::session_at;
use super::store_tests::record;
use super::test_platform::TestPlatform;
use super::volume_fixture::{
    MEDIA, TestVolume, ample_io, attach_under, bootstrap, device_byte, fenced, step,
};
use super::warm_cycle::{arena_on, payload, warmed};
use super::warm_sim::{HOLD_SKIPS_RESTORE, checkpointed, inline, layout, storage};
use super::{
    Advance, CaptureEntry, IO_UNIT, MetadataOutcome, Readiness, ReserveError, ServingAuthority,
    Storage, WarmSource, WritableFill,
};
use crate::failover::records::{NamedCheckpoint, ShardRecord};

const MODEL: &[u8] = include_bytes!("../../../../tla/Recovery.tla");
/// The device steps one wait of the driver may take.
const TURNS: usize = 256;
/// The slots of the storage, which bound the entries of a checkpoint.
const SLOTS: usize = 64;

/// A committed behavior: its name, its file, and the recipe that the file must hold.
type Committed = (&'static str, &'static str, &'static [&'static str]);
const RECOVER_REUSE: Committed = (
    "recoverReuse",
    include_str!("recovery_replay_fixtures/recoverReuse.json"),
    &[
        "Fill(1,1)",
        "Land(1,1,1)",
        "Publish(1,1)",
        "Crash",
        "Replay",
        "Recover",
        "Reuse(2)",
    ],
);
const OLD_LAND: Committed = (
    "oldLand",
    include_str!("recovery_replay_fixtures/oldLand.json"),
    &[
        "Fill(1,1)",
        "Land(1,1,1)",
        "Publish(1,1)",
        "Fill(2,2)",
        "Crash",
        "OldLand(2,2,2)",
        "Recover",
        "Reuse(2)",
    ],
);
const OLD_DROP_REFILL: Committed = (
    "oldDropRefill",
    include_str!("recovery_replay_fixtures/oldDropRefill.json"),
    &[
        "Fill(1,1)",
        "Fill(2,2)",
        "Land(1,1,1)",
        "Publish(1,1)",
        "Crash",
        "OldDrop(2,2,2)",
        "Replay",
        "Recover",
        "Fill(2,2)",
        "Land(2,3,2)",
    ],
);

/// The file of a behavior: TLC's dump of it, and the head that the file puts ahead of the dump.
#[derive(Deserialize)]
struct Fixture {
    recipe: Vec<String>,
    steps: usize,
    model_sha256: String,
    behavior: Dump,
}

#[derive(Deserialize)]
struct Dump {
    counterexample: Counterexample,
}

/// TLC's numbered states, and between each two of them the action of the directed module that joins them.
#[derive(Deserialize)]
struct Counterexample {
    state: Vec<(usize, State)>,
    action: Vec<(IgnoredAny, Action, IgnoredAny)>,
}

#[derive(Deserialize)]
struct Action {
    name: String,
    parameters: Vec<String>,
    context: BTreeMap<String, u8>,
}

/// The variables of a model state that the replay reads, under the model's names; `at` is the directed module's count
/// of the steps taken, and the two labels and the two units are numbered from 1.
#[derive(Deserialize)]
struct State {
    at: usize,
    done: String,
    vol: Volatile,
    per: Persistent,
    old: Old,
}

#[derive(Deserialize)]
struct Volatile {
    index: [u8; 2],
    queue: BTreeSet<Queued>,
    replayed: u64,
    reused: BTreeSet<u8>,
}

#[derive(Deserialize)]
struct Persistent {
    media: [Record; 2],
    roots: BTreeSet<Record>,
}

#[derive(Deserialize)]
struct Old {
    q: BTreeSet<Queued>,
}

/// A record of the model: its label and its generation, both zero for an empty unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
struct Record {
    l: u8,
    g: u8,
}

/// A write of the model: its record and the unit it goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
struct Queued {
    r: Record,
    u: u8,
}

/// One step of a recipe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Fill(u8, u8),
    Land(Queued),
    Publish(Record),
    Crash,
    OldLand(Queued),
    OldDrop(Queued),
    Replay,
    Recover,
    Reuse(u8),
}

impl Action {
    /// The recipe entry and the step of this action where it is the directed module's `n`-th: the action's name behind
    /// `Take`, and its arguments behind the first, which counts the step.
    fn step(&self, n: usize) -> Option<(String, Step)> {
        let name = self.name.strip_prefix("Take")?;
        let arguments = self.parameters.iter();
        let arguments = arguments.map(|name| self.context.get(name).copied());
        let arguments = arguments.collect::<Option<Vec<u8>>>()?;
        let (count, rest) = arguments.split_first()?;
        let queued = |l, g, u| Queued {
            r: Record { l, g },
            u,
        };
        let step = match (name, rest) {
            ("Fill", &[l, u]) => Step::Fill(l, u),
            ("Land", &[l, g, u]) => Step::Land(queued(l, g, u)),
            ("Publish", &[l, g]) => Step::Publish(Record { l, g }),
            ("Crash", []) => Step::Crash,
            ("OldLand", &[l, g, u]) => Step::OldLand(queued(l, g, u)),
            ("OldDrop", &[l, g, u]) => Step::OldDrop(queued(l, g, u)),
            ("Replay", []) => Step::Replay,
            ("Recover", []) => Step::Recover,
            ("Reuse", &[u]) => Step::Reuse(u),
            _ => return None,
        };
        let rest: Vec<String> = rest.iter().map(u8::to_string).collect();
        let entry = match rest.is_empty() {
            true => name.to_owned(),
            false => format!("{name}({})", rest.join(",")),
        };
        (usize::from(*count) == n).then_some((entry, step))
    }
}

/// The initial state of the behavior in `json`, and each step with the state behind it, once the file's head names the
/// digest of [`MODEL`], as many steps as `recipe` with a state behind each, and `recipe` itself, which TLC's printed
/// actions give as well.
fn parsed(json: &str, recipe: &[&str]) -> Result<(State, Vec<(Step, State)>), String> {
    let fixture: Fixture = serde_json::from_str(json).map_err(|e| format!("fixture json: {e}"))?;
    let digest: String = Sha256::digest(MODEL)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if fixture.model_sha256 != digest {
        return Err("fixture model digest".into());
    }
    let Counterexample { state, action } = fixture.behavior.counterexample;
    let counted = (0..).zip(&state).all(|(n, (_, state))| state.at == n);
    let mut states = state.into_iter().map(|(_, state)| state);
    let first = states.next().ok_or("fixture steps")?;
    let (head, printed) = (fixture.recipe, action.len());
    if !counted || [fixture.steps, head.len(), printed, states.len()] != [recipe.len(); 4] {
        return Err("fixture steps".into());
    }
    let printed = (1..).zip(&action).map(|(n, (_, action, _))| action.step(n));
    let printed: Option<(Vec<String>, Vec<Step>)> = printed.collect();
    let (entries, steps) = printed.ok_or("fixture recipe")?;
    if head != recipe || entries != recipe {
        return Err("fixture recipe".into());
    }
    Ok((first, steps.into_iter().zip(states).collect()))
}

/// How the replay drives the storage: as the module doc's table says, or with the one departure of a control.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Driver {
    Faithful,
    /// An `OldLand` makes no call.
    OldLandSkipped,
    /// The second tenure attaches with no warm source.
    AttachesCold,
    /// The warm load's hold restores no extent into the allocator, the planted defect [`HOLD_SKIPS_RESTORE`].
    HoldSkipsRestore,
}

/// The first unit and the length of an extent, in units of the volume.
type Extent = (u64, u32);

fn extent(locator: ExtentLocator) -> Extent {
    (locator.start_unit(), locator.len_units())
}

/// The identity in the record header that starts `bytes`, the whole bytes of a record's extent; `None` where no whole
/// header stands there.
fn identity(format: &ValidRecordConfig, bytes: &[u8]) -> Option<RecordIdentity> {
    let claimed = claim_header(Crc32c::detect(), format, bytes).ok()?;
    Some(claimed.identity)
}

/// What a dead tenure leaves at the device: its control half and the commands of each write it had not seen land.
struct Dead {
    control: SimControl,
    writes: Vec<(Queued, Vec<CommandToken>)>,
}

/// The medium, what the model's names stand for, and what a tenure leaves behind.
struct World {
    driver: Driver,
    medium: Media,
    /// The identity that each model record's fill took and the unit it names.
    records: BTreeMap<Record, (RecordIdentity, u8)>,
    /// The extent of each unit that a reservation named, and the byte of the medium where it begins.
    units: BTreeMap<u8, (Extent, usize)>,
    /// The checkpoint that a `Publish` wrote.
    named: Option<NamedCheckpoint>,
    dead: Option<Dead>,
    /// The writes that an `OldDrop` took out of the model's queue.
    dropped: BTreeSet<Queued>,
}

impl World {
    /// Lets model unit `unit` stand for the extent at `locator`: the one its earlier reservation took, and apart from
    /// every other unit's.
    fn take(
        &mut self,
        storage: &Storage<TestPlatform>,
        unit: u8,
        locator: ExtentLocator,
    ) -> Result<(), String> {
        let taken = extent(locator);
        let end = |(start, len): Extent| start + u64::from(len);
        let stands = |(known, (held, _)): (&u8, &(Extent, usize))| match *known == unit {
            true => *held == taken,
            false => end(*held) <= taken.0 || end(taken) <= held.0,
        };
        if !self.units.iter().all(stands) {
            return Err(format!("extent of unit {unit}"));
        }
        self.units
            .insert(unit, (taken, device_byte(storage, locator)));
        Ok(())
    }

    fn unit(&self, of: Extent) -> Option<u8> {
        let mut named = self.units.iter();
        named.find_map(|(unit, (held, _))| (*held == of).then_some(*unit))
    }

    /// The unit whose extent begins at byte `at` of the medium.
    fn unit_at(&self, at: u64) -> Option<u8> {
        let mut named = self.units.iter();
        named.find_map(|(unit, (_, start))| (*start as u64 == at).then_some(*unit))
    }

    fn record(&self, of: &RecordIdentity) -> Option<Record> {
        let mut named = self.records.iter();
        named.find_map(|(record, (held, _))| (held == of).then_some(*record))
    }

    /// The identity in the record header at the start of `unit`'s extent on the medium; `None` where no whole header
    /// stands there, or no reservation has named the unit.
    fn header(&self, format: &ValidRecordConfig, unit: u8) -> Option<RecordIdentity> {
        let ((_, len), at) = self.units.get(&unit)?;
        let end = *at + *len as usize * IO_UNIT;
        identity(format, &self.medium.borrow()[*at..end])
    }

    /// The records of the checkpoint `named` as the slot reader loads them from the medium; `None` where the slot does
    /// not load whole, or an entry is another than the one its record's reservation took.
    fn checkpoint(&self, named: NamedCheckpoint) -> Option<BTreeSet<Record>> {
        let limits = load_limits(SLOTS);
        let entries = whole_entries(&layout(), named, limits, &self.medium.borrow())?;
        let record = |entry: CaptureEntry| {
            let record = self.record(&identity_of(&entry))?;
            let [bits] = entry.extents[..] else {
                return None;
            };
            let held = self.unit(extent(ExtentLocator::from_bits(bits)));
            (held == Some(self.records[&record].1)).then_some(record)
        };
        entries.into_iter().map(record).collect()
    }

    /// The writes of the dead tenure that the device holds with no byte moved, each as the record whose header its
    /// command carries and the unit where its range begins; `None` for a command that is no such write.
    fn old_writes(&self, format: &ValidRecordConfig) -> Option<BTreeSet<Queued>> {
        let Some(Dead { control, .. }) = &self.dead else {
            return Some(BTreeSet::new());
        };
        let capture = control.capture();
        let waiting = control.held().into_iter().filter(|command| !command.moved);
        let written = |token: CommandToken| {
            let mut ranges = captured_writes_from(&capture, 0);
            let (_, range) = ranges.find(|(submitted, _)| *submitted == token)?;
            Some(Queued {
                r: self.record(&identity(format, &control.submitted(token)?)?)?,
                u: self.unit_at(range.start())?,
            })
        };
        waiting.map(|command| written(command.token)).collect()
    }

    /// Releases the commands of the dead tenure's `write` and lets the device take them. The bytes they name are those
    /// that the fill submitted: the dropped command table leaves the buffer of each command it had accepted out of the
    /// pools, and the arena of [`replay`] stays mapped past the death.
    fn old_land(&self, write: Queued) -> Result<(), String> {
        let Dead { control, writes } = self.dead.as_ref().ok_or("no tenure died")?;
        let held = writes.iter().find(|(held, _)| *held == write);
        let (_, commands) = held.ok_or("the dead tenure left no such write")?;
        for command in commands {
            control.release(*command);
        }
        control.tick(commands.len() as u32);
        Ok(())
    }
}

/// A fill between its reservation and its publication.
struct Open<'s, 'a> {
    write: Queued,
    fill: WritableFill<'s, 'a, TestPlatform>,
    commands: Vec<CommandToken>,
}

/// One incarnation: its storage with a volume attached, and what the driver holds of it.
struct Tenure<'s, 'a> {
    storage: &'s Storage<TestPlatform>,
    open: Vec<Open<'s, 'a>>,
    reused: Vec<ExtentReservation<'s, TestPlatform>>,
    volume: TestVolume<'s, 'a>,
    control: SimControl,
    /// Whether the tenure stands behind the death.
    second: bool,
    /// Whether the storage admits a reservation: from the attach in the first tenure, and in the second from the
    /// driver's end of the hold on fills.
    admits: bool,
}

impl<'s, 'a> Tenure<'s, 'a> {
    /// Attaches `storage` over the world's medium: cold and live in the first tenure, and in the second warm from the
    /// checkpoint that the `Publish` wrote, at the loaded stage with its replay begun.
    fn attach(
        world: &World,
        storage: &'s Storage<TestPlatform>,
        arena: &'a BufferArena<TestPlatform>,
        second: bool,
    ) -> Result<Self, String> {
        let session = session_at(3, u32::from(second));
        let warm = second && world.driver != Driver::AttachesCold;
        let source = warm.then(|| {
            let record = ShardRecord {
                checkpoint: world.named,
                ..record()
            };
            WarmSource::new(&record, layout(), &session, &fenced(&[]))
        });
        let authority = ServingAuthority::fixture_under(session);
        let authority = match source {
            Some(source) => warmed(authority, source.ok_or("no checkpoint to attach from")?),
            None => authority.laid_out(layout()),
        };
        let attached = attach_under(storage, arena, &world.medium, authority);
        let (volume, control) = attached.map_err(|error| format!("attach {error:?}"))?;
        let mut tenure = Self {
            storage,
            open: Vec::new(),
            reused: Vec::new(),
            volume,
            control,
            second,
            admits: !second,
        };
        if !warm {
            bootstrap(&mut tenure.volume, &tenure.control);
            return Ok(tenure);
        }
        tenure.turn("the warm load", |tenure| {
            !tenure.volume.readiness().initializing()
        })?;
        let outcome = tenure.volume.metadata_outcome();
        if outcome != MetadataOutcome::Open {
            return Err(format!("warm load {outcome:?}"));
        }
        let began = tenure.volume.begin_replay(storage.feed_contract(), 0);
        began.map_err(|error| format!("begin replay {error:?}"))?;
        Ok(tenure)
    }

    /// Steps the device and the volume until `done` holds, at most [`TURNS`] times.
    fn turn(&mut self, what: &str, mut done: impl FnMut(&mut Self) -> bool) -> Result<(), String> {
        let mut out = Vec::with_capacity(16);
        let mut turns = 0;
        while !done(self) {
            if turns == TURNS {
                return Err(format!("{what} stayed unfinished for {TURNS} device steps"));
            }
            step(&mut self.volume, &self.control, &mut out);
            out.clear();
            turns += 1;
        }
        Ok(())
    }

    fn act(&mut self, world: &mut World, step: Step) -> Result<(), String> {
        match step {
            Step::Fill(l, u) => {
                // The model issues its generations in order, one a fill.
                let g = world.records.len() as u8 + 1;
                let r = Record { l, g };
                self.fill(world, Queued { r, u })
            }
            Step::Land(write) => {
                let open = self.open.iter().position(|open| open.write == write);
                let open = open.ok_or("land of no open fill")?;
                for command in &self.open[open].commands {
                    self.control.release(*command);
                }
                self.turn("the fill's write", |tenure| {
                    tenure.open[open].fill.is_ready(&tenure.volume)
                })
            }
            Step::Publish(record) => self.publish(world, record),
            Step::Replay => match self.storage.advance_coverage(self.applied() + 1) {
                Ok(Advance::Advanced) => Ok(()),
                other => Err(format!("replay {other:?}")),
            },
            // A tenure that attached cold is live from its start and has no replay to complete.
            Step::Recover if world.driver == Driver::AttachesCold => Ok(()),
            Step::Recover => {
                let completed = self.volume.complete_replay();
                completed.map_err(|error| format!("recover {error:?}"))?;
                Ok(())
            }
            Step::Reuse(unit) => {
                self.end_hold()?;
                let reserved = self.storage.reserve(Some(4), Some(40), &mut budget());
                let reserved = reserved.map_err(|error| format!("reuse {error:?}"))?;
                world.take(self.storage, unit, reserved.locator())?;
                self.reused.push(reserved);
                Ok(())
            }
            Step::Crash | Step::OldLand(_) | Step::OldDrop(_) => {
                Err("a standing tenure takes no such step".into())
            }
        }
    }

    /// Ends the hold on the second tenure's fills ahead of its first reservation. The warm load's commit refuses every
    /// reservation until then: the one made here ahead of that end is refused, and the step's own, behind it, is
    /// admitted.
    fn end_hold(&mut self) -> Result<(), String> {
        if !std::mem::replace(&mut self.admits, true) {
            let held = self.storage.reserve(Some(4), Some(40), &mut budget());
            if held.as_ref().err() != Some(&ReserveError::Bootstrapping) {
                return Err("a reservation ahead of the hold's end was not held".into());
            }
            self.storage.readiness.opened();
        }
        Ok(())
    }

    /// Fills `write`'s record under its label's key and holds the commands that the fill submits.
    fn fill(&mut self, world: &mut World, write: Queued) -> Result<(), String> {
        self.end_hold()?;
        let (object, bytes) = (key(write.r.l), payload(write.r.l));
        let fill = reserved(self.storage, &object, &bytes[4..]);
        let mut fill = fill.map_err(|error| format!("fill {error:?}"))?;
        let locator = self.storage.pool().records()[fill.id().slot_index()].locator();
        world.take(self.storage, write.u, locator)?;
        let identity = RecordIdentity {
            key: object,
            allocation: fill.id().record_tag(),
            session: self.volume.tenure_session(),
            version: 0,
        };
        world.records.insert(write.r, (identity, write.u));
        let logged = self.control.logged();
        let received = fill.receive(&mut self.volume, &bytes, &mut ample_io());
        let commands = writes_logged_from(&self.control, logged);
        let progress = fill.progress(&self.volume);
        if received != Ok(bytes.len()) || progress.submitted_units != progress.len_units {
            return Err(format!("fill took {received:?}, {progress:?}"));
        }
        for command in &commands {
            self.control.hold(*command);
        }
        self.open.push(Open {
            write,
            fill,
            commands,
        });
        Ok(())
    }

    /// Publishes the open fill of `record`, then captures the storage's members and writes their checkpoint.
    fn publish(&mut self, world: &mut World, record: Record) -> Result<(), String> {
        let open = self.open.iter().position(|open| open.write.r == record);
        let open = self.open.remove(open.ok_or("publication of no open fill")?);
        let shard = self.volume.tenure().shard();
        let volume = &mut self.volume;
        let published = open.fill.publish(volume, DEADLINE, TRIES, &mut budget());
        published.map_err(|error| format!("publish {error:?}"))?;
        let (_, _, named) = checkpointed(self.storage, volume, &self.control, shard, None);
        world.named = Some(named);
        Ok(())
    }

    /// The death: the fills, the reservations and the volume drop, and the device keeps the commands it holds.
    fn die(self) -> Dead {
        let unready = self.open.iter();
        let unready = unready.filter(|open| !open.fill.is_ready(&self.volume));
        Dead {
            writes: unready
                .map(|open| (open.write, open.commands.clone()))
                .collect(),
            control: self.control.clone(),
        }
    }

    /// The identity that a volume's read under a lease on label `l`'s key asks for, where the storage grants one.
    fn binding(&self, l: u8) -> Result<Option<RecordIdentity>, String> {
        let reader = self.storage.register();
        let mut reader = reader.map_err(|error| format!("registration {error:?}"))?;
        match lookup(&mut reader, &key(l), TRIES) {
            Ok(lease) => {
                let (pool, slot) = (self.storage.pool(), lease.id().slot_index());
                Ok(Some(RecordIdentity {
                    key: key(l),
                    allocation: lease.id().record_tag(),
                    session: pool.generations()[slot].load(Ordering::Relaxed),
                    version: pool.versions()[slot].load(Ordering::Relaxed),
                }))
            }
            Err(LookupError::Missing) => Ok(None),
            // A restored slot grants no lease below live.
            Err(LookupError::Contended) if self.volume.readiness().below_live() => Ok(None),
            Err(error) => Err(format!("binding of label {l} {error:?}")),
        }
    }

    fn applied(&self) -> u64 {
        let words = self.storage.pool().journal_words();
        words.applied.load(Ordering::Relaxed)
    }

    /// The units of the reservations that the tenure keeps, each by the extent that the pool holds for it; `None` where
    /// the pool holds none for one of them.
    fn reserved_units(&self, world: &World) -> Option<BTreeSet<u8>> {
        let mut held = Vec::new();
        self.storage.held_extents_into(&mut held).ok()?;
        let unit = |kept: &ExtentReservation<'_, TestPlatform>| {
            let held = held.iter().find(|held| held.holder == kept.id())?;
            world.unit_at(held.bytes.start)
        };
        self.reused.iter().map(unit).collect()
    }
}

/// Compares the world, and `tenure` where one stands, with the model state `state`, and names the first component that
/// differs. `format` is the record format of both tenures' storages.
fn agree(
    world: &World,
    format: &ValidRecordConfig,
    tenure: Option<&Tenure<'_, '_>>,
    state: &State,
) -> Result<(), String> {
    let mut granted = false;
    for (l, g) in (1..).zip(state.vol.index) {
        let bound = tenure.map_or(Ok(None), |tenure| tenure.binding(l))?;
        granted |= bound.is_some();
        let named = (g != 0).then_some(Record { l, g });
        if bound.map(|identity| world.record(&identity)) != named.map(Some) {
            return Err(format!("binding of label {l}"));
        }
    }
    let unready = tenure.iter().flat_map(|tenure| {
        let open = tenure.open.iter();
        open.filter(|open| !open.fill.is_ready(&tenure.volume))
    });
    if unready.map(|open| open.write).collect::<BTreeSet<_>>() != state.vol.queue {
        return Err("open fills".into());
    }
    if tenure.map_or(0, Tenure::applied) != state.vol.replayed {
        return Err("feed position".into());
    }
    let reused = tenure.map_or(Some(BTreeSet::new()), |tenure| tenure.reserved_units(world));
    if reused.as_ref() != Some(&state.vol.reused) {
        return Err("reservations".into());
    }
    for (unit, held) in (1..).zip(state.per.media) {
        let header = world.header(format, unit);
        let named = (held != Record { l: 0, g: 0 }).then_some(held);
        if header.map(|identity| world.record(&identity)) != named.map(Some) {
            return Err(format!("header of unit {unit}"));
        }
    }
    let written = world.named.map(|named| world.checkpoint(named));
    let named = (!state.per.roots.is_empty()).then_some(&state.per.roots);
    if written.as_ref().map(Option::as_ref) != named.map(Some) {
        return Err("checkpoint entries".into());
    }
    // The device holds the dropped writes beside the model's queue, which no longer names them.
    let queued = state.old.q.is_disjoint(&world.dropped);
    let held: BTreeSet<Queued> = state.old.q.union(&world.dropped).copied().collect();
    if !queued || world.old_writes(format) != Some(held) {
        return Err("old writes".into());
    }
    let phase = tenure.map_or("crashed", |tenure| match tenure.volume.readiness() {
        Readiness::Live if !tenure.second => "running",
        Readiness::Live if granted => "Recovered",
        Readiness::Live => "Withheld",
        below if tenure.second && below.below_live() => "crashed",
        _ => "ended",
    });
    if phase != state.done {
        return Err("phase".into());
    }
    Ok(())
}

/// The planted defect [`HOLD_SKIPS_RESTORE`] on this thread while the value lives.
struct Planted;

impl Planted {
    fn arm() -> Self {
        HOLD_SKIPS_RESTORE.set(true);
        Self
    }
}

impl Drop for Planted {
    fn drop(&mut self) {
        HOLD_SKIPS_RESTORE.set(false);
    }
}

/// Replays the behavior `json`, which holds `recipe`, under `driver` to its last state, or gives the first disagreement
/// with the index of its state, the initial one being 0. A file that [`parsed`] refuses gives an error with no index,
/// ahead of any step.
fn replay(json: &str, recipe: &[&str], driver: Driver) -> Result<(), String> {
    let (first, path) = parsed(json, recipe)?;
    let _planted = (driver == Driver::HoldSkipsRestore).then(Planted::arm);
    let arena = arena_on(TestPlatform::heap(4096));
    let mut world = World {
        driver,
        medium: media(MEDIA),
        records: BTreeMap::new(),
        units: BTreeMap::new(),
        named: None,
        dead: None,
        dropped: BTreeSet::new(),
    };
    let mut path = (1..).zip(path);
    inline(|| {
        for second in [false, true] {
            let storage = storage(1);
            let format = storage.record;
            let mut tenure = None;
            if !second {
                tenure = Some(Tenure::attach(&world, &storage, &arena, second)?);
                agree(&world, &format, tenure.as_ref(), &first)
                    .map_err(|error| format!("state 0: {error}"))?;
            }
            for (n, (step, state)) in path.by_ref() {
                let at = |error: String| format!("state {n}: {error}");
                match step {
                    Step::Crash => {
                        world.dead = tenure.take().map(Tenure::die);
                        drop(tenure);
                        drop(storage);
                        agree(&world, &format, None, &state).map_err(at)?;
                        break;
                    }
                    Step::OldLand(_) if driver == Driver::OldLandSkipped => {}
                    Step::OldLand(write) => world.old_land(write).map_err(at)?,
                    Step::OldDrop(write) => {
                        world.dropped.insert(write);
                    }
                    step => {
                        if tenure.is_none() {
                            let attached = Tenure::attach(&world, &storage, &arena, second);
                            tenure = Some(attached.map_err(at)?);
                        }
                        let tenure = tenure.as_mut().expect("a tenure stands");
                        tenure.act(&mut world, step).map_err(at)?;
                    }
                }
                agree(&world, &format, tenure.as_ref(), &state).map_err(at)?;
            }
        }
        match path.next() {
            Some((n, _)) => Err(format!("state {n}: not reached")),
            None => Ok(()),
        }
    })
}

/// Each committed behavior replays with every compared value equal at its initial state and after each of its steps, 25
/// together.
#[test]
fn committed_recovery_behaviors_replay() {
    for (name, json, recipe) in [RECOVER_REUSE, OLD_LAND, OLD_DROP_REFILL] {
        let replayed = replay(json, recipe, Driver::Faithful);
        replayed.unwrap_or_else(|error| panic!("{name}: {error}"));
    }
}

/// A driver that departs from the model in one call fails at the state where the departure shows: the unit that a
/// skipped old landing leaves empty; the phase of a second tenure that attached cold and so is live at `begin_replay`,
/// or, where `Recover` makes the attach, the label it does not restore; and the extent that a reservation takes from
/// under a restored entry where the warm load's hold restores none.
#[test]
fn a_driver_that_departs_from_the_model_fails_at_its_state() {
    for ((name, json, recipe), driver, error) in [
        (
            OLD_LAND,
            Driver::OldLandSkipped,
            "state 6: header of unit 2",
        ),
        (RECOVER_REUSE, Driver::AttachesCold, "state 5: phase"),
        (
            OLD_LAND,
            Driver::AttachesCold,
            "state 7: binding of label 1",
        ),
        (
            RECOVER_REUSE,
            Driver::HoldSkipsRestore,
            "state 7: extent of unit 2",
        ),
    ] {
        let failed = replay(json, recipe, driver).unwrap_err();
        assert_eq!(failed, error, "{name} under {driver:?}");
    }
}

/// TLC's list of the behavior's states or of its actions, as `part` names it.
fn printed<'v>(fixture: &'v mut Value, part: &str) -> &'v mut Value {
    &mut fixture["behavior"]["counterexample"][part]
}

/// The model state of index `n` in a fixture.
fn state(fixture: &mut Value, n: usize) -> &mut Value {
    &mut printed(fixture, "state")[n][1]
}

/// Each edit of one recorded state, made alone, fails its behavior at that state on the component it changes. The first
/// of the checkpoint's is at a state that neither `Publish` nor `Recover` gives, and the second puts another entry in
/// the place of the recorded one; the second of the old writes puts back the write that `OldDrop` took out.
#[test]
fn an_altered_recovery_behavior_fails_at_the_state_it_changes() {
    type Edit = fn(&mut Value);
    let rows: [(Committed, &str, Edit); 10] = [
        (RECOVER_REUSE, "state 3: binding of label 1", |fixture| {
            state(fixture, 3)["vol"]["index"] = json!([0, 0]);
        }),
        (OLD_DROP_REFILL, "state 3: open fills", |fixture| {
            state(fixture, 3)["vol"]["queue"] = json!([]);
        }),
        (RECOVER_REUSE, "state 5: feed position", |fixture| {
            state(fixture, 5)["vol"]["replayed"] = json!(2);
        }),
        (RECOVER_REUSE, "state 7: reservations", |fixture| {
            state(fixture, 7)["vol"]["reused"] = json!([]);
        }),
        (OLD_LAND, "state 6: header of unit 2", |fixture| {
            state(fixture, 6)["per"]["media"][1] = json!({ "l": 1, "g": 1 });
        }),
        (RECOVER_REUSE, "state 5: checkpoint entries", |fixture| {
            state(fixture, 5)["per"]["roots"] = json!([]);
        }),
        (OLD_LAND, "state 5: checkpoint entries", |fixture| {
            state(fixture, 5)["per"]["roots"] = json!([{ "l": 2, "g": 2 }]);
        }),
        (OLD_LAND, "state 5: old writes", |fixture| {
            state(fixture, 5)["old"]["q"] = json!([]);
        }),
        (OLD_DROP_REFILL, "state 6: old writes", |fixture| {
            state(fixture, 6)["old"]["q"] = json!([{ "r": { "l": 2, "g": 2 }, "u": 2 }]);
        }),
        (RECOVER_REUSE, "state 5: phase", |fixture| {
            state(fixture, 5)["done"] = json!("Recovered");
        }),
    ];
    for ((_, json, recipe), error, edit) in rows {
        let failed = replay(&altered(json, edit), recipe, Driver::Faithful).unwrap_err();
        assert_eq!(failed, error);
    }
}

/// A behavior pinned to another text of the model, one whose head states another step count or whose states are not one
/// more, and one whose recipe or whose printed action is another are refused by name, ahead of any step; so are a file
/// that ends a step early in each of its parts and one whose head and printed action agree on another recipe.
#[test]
fn a_recovery_behavior_of_another_model_text_step_count_or_recipe_is_refused() {
    type Edit = fn(&mut Value);
    let rows: [(&str, Edit); 7] = [
        ("fixture model digest", |fixture| {
            fixture["model_sha256"] = json!("0".repeat(64));
        }),
        ("fixture steps", |fixture| fixture["steps"] = json!(6)),
        ("fixture steps", |fixture| {
            printed(fixture, "state").as_array_mut().unwrap().pop();
        }),
        ("fixture steps", |fixture| {
            fixture["steps"] = json!(6);
            fixture["recipe"].as_array_mut().unwrap().pop();
            printed(fixture, "action").as_array_mut().unwrap().pop();
            printed(fixture, "state").as_array_mut().unwrap().pop();
        }),
        ("fixture recipe", |fixture| {
            fixture["recipe"][6] = json!("Reuse(1)");
        }),
        ("fixture recipe", |fixture| {
            printed(fixture, "action")[4][1]["name"] = json!("TakeRecover");
        }),
        ("fixture recipe", |fixture| {
            fixture["recipe"][6] = json!("Reuse(1)");
            printed(fixture, "action")[6][1]["context"]["u"] = json!(1);
        }),
    ];
    let (_, json, recipe) = RECOVER_REUSE;
    for (error, edit) in rows {
        let refused = replay(&altered(json, edit), recipe, Driver::Faithful);
        assert_eq!(refused.unwrap_err(), error);
    }
}
