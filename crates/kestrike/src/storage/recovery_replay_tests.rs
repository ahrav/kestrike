//! Replays five directed behaviors of the recovery model `tla/Recovery.tla` against the storage's recovery: two heap
//! storages, one a tenure, over one simulated medium and one in-memory store of the shard's coverage pages.
//!
//! Each file under `recovery_replay_fixtures` holds one behavior as TLC printed it, with its recipe, its step count
//! and the SHA-256 of the model's text. The section "Replay against the storage's recovery" of `tla/README.md` holds
//! the directed module that gives the five behaviors and the places where the code and the model part.
//!
//! # The driver
//!
//! | Model step | Calls |
//! | --- | --- |
//! | `Fill(l, u)` | a fill's begin and reservation under label `l`'s key, its whole payload received, its write commands held at the device |
//! | `Land(w)` | the commands released, then device steps until the fill is ready |
//! | `Publish(r)` | the fill's publication, then a capture pass and its checkpoint, written; in a behavior with two publications the pass is ended too |
//! | `RequestExclude(r)` | none: the driver marks the request from the step alone |
//! | `Exclude(r)` | the storage's invalidation of the key of `r`'s label, then the write of `r`'s key and version to the store's coverage page, whose reply the driver keeps |
//! | `Ack(r)` | the tenure's fencing takes that reply and must answer `Done` |
//! | `LiveInvalidate(l)` | the storage's invalidation of label `l`'s key, with no advance of the applied position, which the model counts in a replay alone; the driver keeps the record it removed as the feed's next event |
//! | `FreshAck(c)` | none: no production item acknowledges a feed position or holds the floor |
//! | `Crash` | the volume and its storage dropped; the control half of the simulated device outlives them |
//! | `OldLand(w)` | the dead tenure's commands of `w` released, then a device tick that takes them |
//! | `OldDrop(w)` | the same, each command first marked for the device to lose it with no byte moved |
//! | `Replay` | the warm attach up to its loaded stage and `begin_replay`, where no earlier step made them; if the next position holds an event, open the suffix log and invalidate its label's key again, stopping on failure; then the advance by one feed position |
//! | `Recover` | the same attach where no `Replay` made it, then `complete_replay` |
//! | `Reuse(u)` | one reservation, kept to the end |
//!
//! Each tenure fences the store's two coverage pages ahead of its attach, and the second tenure's warm source takes the
//! coverage that its own fence read. The store is a double in memory that commits each write and answers it at once. No
//! owner runs: the order of the removal, the page's write and its answer is the driver's, and no cache client gets a
//! reply.
//!
//! In a behavior with two publications the driver ends each capture pass, without the proof that a host's Publish
//! takes, so the first tenure requires no suffix log and its removals leave no record there. On a host, invalidating a
//! still-bound checkpoint entry appends a suffix removal or fails. Applying that record excludes the entry without
//! coverage or redelivery; these loads read no such record. The other behaviors leave their one pass in flight, so
//! `oldLand` begins a fill beside it.
//!
//! In a behavior that reserves behind its recovery the driver ends the storage's hold on fills by hand, once, ahead of
//! the first reservation, which the storage refuses until then, with no suffix log open. In production the open of the
//! tenure's suffix log ends that hold unless a slot data unit failed or was lost, a shared-tail member was omitted for
//! lack of a usable place, or a left tail was at or above the bound; in those cases the hold stands until the tenure's
//! first committed or confirmed Publish. The model has no such step, and the replay shows nothing of when an owner
//! opens.
//!
//! Ahead of the one redelivery the driver opens the second tenure's suffix log by hand, which is no step of the model
//! either and ends that hold as well. A warm load requires that log, and until it is open an invalidation that reaches
//! the suffix append for a restored key fails with `History`;
//! `a_warm_loaded_volume_captures_the_entries_it_restored` holds that refusal at `Live`. A host opens the log only once
//! readiness reads `Live`, and it completes a replay with no event delivered, so `invalidateRedeliver` shows the
//! storage's part under an open log and nothing of a host's replay. The storage takes the advance and the replay's end
//! on its caller's word: an otherwise valid advance can pass a refused redelivery. The redelivery ends the binding at
//! `Replay`, where the model leaves the label out at `Recover`; no restored label has a lease between the two, so no
//! compared value tells them apart.
//!
//! # What is compared
//!
//! A label is a key; a generation is the identity its fill took, the allocation and the tenure's session; a unit is the
//! extent that the first reservation named for it took. After each step, and at the initial state, each of these equals
//! the model's value, read from the storage, the volume, the medium, the control half of the simulated device or the
//! store, or kept by the driver as the last two of the list say:
//!
//! - the binding of each label, as a granted lease: the identity and the extent that the lease and its slot name, and
//!   beside them those in the request that the volume builds from the lease to read the record (`vol.index`);
//! - the open fills that are not ready (`vol.queue`), the applied feed position (`vol.replayed`) and the
//!   reservations the recovered tenure holds (`vol.reused`);
//! - the record header on each unit's extent (`per.media`), which the record format's own check takes for a header of an
//!   object's sole extent, at index and payload offset zero, and no whole header of any kind on an empty unit, whose
//!   extent the format's scan refuses and each byte of which is the one that the medium was made with, a unit that no
//!   reservation has named standing for an empty one;
//! - the entries of the last written checkpoint, read from its slot on the medium, and ahead of the first one that none
//!   is named (`per.roots`);
//! - the write commands of the dead tenure that the device holds (`old.q`), each with such a header and with a range
//!   that begins and ends where the extent of its fill does;
//! - the exclusions, as the keys and versions that the store's coverage pages hold (`excl`), where the driver fills
//!   generation `g` of a label at version `g` of its key;
//! - the phase (`done`): `running` while the first tenure is live; `crashed` with no volume attached or a second tenure
//!   below live; `Recovered` and `Withheld` with the second tenure live, with and without a granted label;
//! - the observation of each exclusion, as the driver's mark of the request and of the fencing's `Done` (`obs`);
//! - the feed with its last position, as the driver's list of the records whose bindings the storage's live
//!   invalidations returned as ended (`fresh.feed`, `fresh.top`).
//!
//! The marks and the list outlive the death in the driver alone. A call that answers otherwise ends the step ahead of
//! their comparison, so what they show of the code is that answer.
//!
//! The model has no length of a record. The request of each granted lease is held to the end of its record's last
//! sector, which for the payload of every fill here is 512 bytes into the extent, so a restored locator keeps the bound
//! of its read.
//!
//! The check of a header expects the identity that a fill took, and the session of the tenure that is live, or of the
//! first one where none is. It asks neither the bound nor the framing that a read of the volume asks of a header. The
//! identity that the format's scan reads there has to be that fill's as well. A session is the word that the driver
//! handed to the tenure's attach, and while the tenure is live its volume's own session has to be that word.
//!
//! Ahead of any step each action that TLC printed is held to the numbered states beside it: the two states printed at
//! its ends are those two, in every variable of the model. A state printed with a member named twice is refused.
//!
//! With no volume attached the driver reads the medium, the control half and the store, and takes no binding, no open
//! fill, no reservation and feed position 0. Ahead of the first `Publish` it holds no checkpoint's name, and ahead of
//! `Crash` no dead tenure: there it takes no checkpoint and an empty old queue. An open fill goes by the write that its
//! `Fill` step named, and the checkpoint is read at the slot that its `Publish` staged. The driver hands that
//! checkpoint to the second tenure in a shard record of its own, with no read-back and no commit to a store. It states
//! no index key pair and no eviction hand, which a host's capture states, so no load here installs a pair.
//!
//! The issuer's last generation, the ghost map of issued generations, the late-landing flag, the feed's floor, the
//! protected extents and the reopen mode's variables are not compared, and neither are the bytes of a record's payload,
//! which the model lacks.
//!
//! # What is not reached
//!
//! No behavior ends `Withheld`, publishes a second record of one label, dies behind a recovery, or loads a checkpoint
//! that lacks a published record, has a damaged slot or stands ahead of a suffix with records. Each load restores a
//! binding: a load that restores none is live at `begin_replay`, ahead of the model's `Recover`, and the driver replays
//! no such recovery. None takes a `Recover` below the floor or a `Reuse` beside a write of the model's old queue. None
//! observes or loses an exclusion acknowledgment, ends a protection, dies between a removal, its page's write and that
//! write's answer, meets a coverage page's write that the store refuses or leaves unknown, or reuses the extent of an
//! excluded or an invalidated record. The death is a drop inside one process: the buffers that the held commands name
//! stay mapped and out of the pools, which the death of a process does not give (OPEN-COMMAND-MEMORY of
//! `docs/storage-assumptions.md`). The section of `tla/README.md` names the six actions left out, and the records
//! `recovery-trace-correspondence` and `recovery-exclusion-and-redelivery-correspondence` of
//! `verification/obligations.json` what holds these parts.
//!
//! # Threads
//!
//! The recovery helpers' jobs run on the test's thread, and each loop of the driver takes a bounded count of device
//! steps. The warm load runs its busy shares on scoped workers that it joins inside a step: their schedule is the
//! host's, and a worker that the host refuses to start ends the load `MetadataFailed`.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::allocation::{ExtentReservation, describes};
use super::checkpoint::tests::{load_limits, whole_entries};
use super::device::sim::{Fault, Media, SimControl, media};
use super::device::{BufferArena, CommandToken, DeviceRange};
use super::extent::ExtentLocator;
use super::keyops_replay_tests::altered;
use super::lookup::LookupError;
use super::lookup_tests::lookup;
use super::owner_fixture::{captured_writes_from, writes_logged_from};
use super::page_coverage::{Cover, Fencing, Interval, PageReply, decode_entries};
use super::publication_tests::DEADLINE;
use super::publish_tests::{TRIES, budget, key};
use super::record::{
    Crc32c, ExpectedHeader, ExtentPosition, RecordConfig, RecordIdentity, ValidRecordConfig,
    claim_header, encode_header, verify_header,
};
use super::recovery::capture_tests::finish;
use super::recovery::delta::identity_of;
use super::recovery::session_at;
use super::store::Client;
use super::store::sim::{MemLog, Shared};
use super::store_tests::{client, page, record, seeded};
use super::tables::SlotState;
use super::test_platform::TestPlatform;
use super::volume_fixture::{
    MEDIA, TestVolume, ample_io, attach_under, bootstrap, device_byte, step,
};
use super::warm_cycle::{arena_on, payload, warmed};
use super::warm_sim::{HOLD_SKIPS_RESTORE, checkpointed, inline, layout, storage};
use super::writable_tests::reserve_at;
use super::{
    Advance, CacheVersion, CaptureEntry, IO_UNIT, MetadataOutcome, Readiness, ReserveError,
    ServingAuthority, Storage, WarmSource, WritableFill,
};
use crate::failover::records::{NamedCheckpoint, ShardRecord, Suffix};
use crate::failover::restart::FENCE_ROUNDS;
use crate::host::plan::{INTERVALS, SUFFIX};
use crate::replay_trace::Unique;

const MODEL: &[u8] = include_bytes!("../../../../tla/Recovery.tla");
/// The device steps one wait of [`Tenure::turn`] may take; the cold bootstrap and the checkpoint's write have bounds of
/// their own.
const TURNS: usize = 256;
/// The slots of the storage, which bound the entries of a checkpoint.
const SLOTS: usize = 64;
/// The bytes of a fill's extent through the last sector of its record, whose header of 116 bytes and payload of 44 end
/// inside the first sector of 512.
const RECORD_END: u64 = 512;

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
const EXCLUDE_ACK: Committed = (
    "excludeAck",
    include_str!("recovery_replay_fixtures/excludeAck.json"),
    &[
        "Fill(1,1)",
        "Land(1,1,1)",
        "Publish(1,1)",
        "Fill(2,2)",
        "Land(2,2,2)",
        "Publish(2,2)",
        "RequestExclude(2,2)",
        "Exclude(2,2)",
        "Ack(2,2)",
        "Crash",
        "Recover",
    ],
);
const INVALIDATE_REDELIVER: Committed = (
    "invalidateRedeliver",
    include_str!("recovery_replay_fixtures/invalidateRedeliver.json"),
    &[
        "Fill(1,1)",
        "Land(1,1,1)",
        "Publish(1,1)",
        "Fill(2,2)",
        "Land(2,2,2)",
        "Publish(2,2)",
        "LiveInvalidate(2)",
        "FreshAck(1)",
        "Crash",
        "Replay",
        "Recover",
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

/// TLC's numbered states, each as its number and a [`State`], and between each two of them the action of the directed
/// module that joins them, printed between the numbered states at its two ends.
#[derive(Deserialize)]
struct Counterexample {
    state: Vec<Unique>,
    action: Vec<(Unique, Action, Unique)>,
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
    excl: BTreeSet<Record>,
    /// The observation of each record's exclusion, by the record as TLC prints it.
    obs: BTreeMap<String, String>,
    fresh: Fresh,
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

#[derive(Deserialize)]
struct Fresh {
    feed: BTreeSet<Event>,
    top: usize,
}

/// An invalidation of the model: the record whose binding it ended and its position in the feed.
#[derive(PartialEq, Eq, PartialOrd, Ord, Deserialize)]
struct Event {
    r: Record,
    at: usize,
}

/// A record of the model: its label and its generation, both zero for an empty unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
struct Record {
    l: u8,
    g: u8,
}

impl Record {
    /// The record as TLC prints it where it is an argument of a function.
    fn printed(self) -> String {
        format!("[l |-> {}, g |-> {}]", self.l, self.g)
    }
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
    RequestExclude(Record),
    Exclude(Record),
    Ack(Record),
    LiveInvalidate(u8),
    FreshAck,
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
            ("RequestExclude", &[l, g]) => Step::RequestExclude(Record { l, g }),
            ("Exclude", &[l, g]) => Step::Exclude(Record { l, g }),
            ("Ack", &[l, g]) => Step::Ack(Record { l, g }),
            ("LiveInvalidate", &[l]) => Step::LiveInvalidate(l),
            ("FreshAck", &[_]) => Step::FreshAck,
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
/// actions give as well, each printed between the two numbered states that it joins, with every variable of both. No
/// numbered state and no end of an action names a member twice.
fn parsed(json: &str, recipe: &[&str]) -> Result<(State, Vec<(Step, State)>), String> {
    let fixture: Fixture = serde_json::from_str(json).map_err(|e| format!("fixture json: {e}"))?;
    let digest: String = Sha256::digest(MODEL)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if fixture.model_sha256 != digest {
        return Err("fixture model digest".into());
    }
    let Counterexample {
        state: numbered,
        action,
    } = fixture.behavior.counterexample;
    let state = (numbered.iter()).map(|Unique(state)| <(usize, State)>::deserialize(state));
    let state: Result<Vec<_>, _> = state.collect();
    let state = state.map_err(|e| format!("fixture json: {e}"))?;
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
    for (n, ((from, _, to), beside)) in (1..).zip(action.iter().zip(numbered.windows(2))) {
        if [from, to] != [&beside[0], &beside[1]] {
            return Err(format!("fixture edge into state {n}"));
        }
    }
    Ok((first, steps.into_iter().zip(states).collect()))
}

/// How the replay drives the storage: as the module doc's table says, or with the one departure of a control.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Driver {
    Faithful,
    /// An `OldLand` and an `OldDrop` release none of the write's commands, which the device therefore keeps.
    OldHeld,
    /// The second tenure attaches with no warm source.
    AttachesCold,
    /// The warm load's hold restores no extent into the allocator, the planted defect [`HOLD_SKIPS_RESTORE`].
    HoldSkipsRestore,
    /// The second tenure's warm source takes a coverage that names no key, whatever the store's pages hold.
    CoversNothing,
    /// A `Replay` opens the suffix log and advances the position, and does not deliver the event again.
    SkipsRedelivery,
    /// The device's capture gives each of a dead tenure's commands one unit more than it was submitted with.
    OldReachesOn,
    /// A `Land` leaves the record's header sealed with the payload offset of the record's body in the place of its
    /// extent's, zero.
    SealsBodyOffset,
    /// A `Fill` leaves such a header on its unit, which the model holds empty until the landing.
    SealsAheadOfLanding,
    /// A `Fill` leaves on its unit a whole header of twice the storage's own chunk length, which the format's scan does
    /// not claim.
    SealsOtherChunkLength,
    /// The check of a record's header takes none that another tenure than the reader's wrote.
    ReadsOwnAlone,
    /// A `Land` behind the death leaves the record's header sealed with the version one below its fill's, and the check
    /// of a record's header overlooks the version.
    OverlooksVersion,
    /// The request that the volume builds from a lease names the version in the place of the session.
    AsksVersionAsSession,
    /// The leased slot names the version one above its fill's, and the request that the volume builds from the lease is
    /// right.
    LeasesNextVersion,
    /// The warm load leaves in each slot a locator built again from its extent's start and unit count alone.
    RebuildsLocators,
    /// What a `Fill` reads of the session word that the attach's authority holds is one above it.
    ReadsNextSession,
}

/// The first unit and the length of an extent, in units of the volume.
type Extent = (u64, u32);

fn extent(locator: ExtentLocator) -> Extent {
    (locator.start_unit(), locator.len_units())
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
    /// The session that the first tenure's attach took, 0 ahead of it.
    first: u64,
    /// The identity that each model record's fill took and the unit it names.
    records: BTreeMap<Record, (RecordIdentity, u8)>,
    /// The extent of each unit that a reservation named, and the byte of the medium where it begins.
    units: BTreeMap<u8, (Extent, usize)>,
    /// The checkpoint that the last `Publish` wrote.
    named: Option<NamedCheckpoint>,
    /// Whether the behavior publishes more than once, so that each `Publish` ends its capture pass.
    republishes: bool,
    dead: Option<Dead>,
    /// The store of the shard's coverage pages, which outlives a tenure.
    store: Shared,
    /// The model's observation of each of its records' exclusion, by the record as TLC prints it.
    observed: BTreeMap<String, String>,
    /// The record whose binding each live invalidation ended, in the order of the feed, whose first position is 1.
    feed: Vec<Record>,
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

    /// The bytes of the medium that `unit`'s extent takes; `None` where no reservation has named the unit.
    fn bytes(&self, unit: u8) -> Option<Range<usize>> {
        let ((_, len), at) = self.units.get(&unit)?;
        Some(*at..*at + *len as usize * IO_UNIT)
    }

    /// The unit whose extent is `range` of the medium, from its first byte to its last.
    fn unit_at(&self, range: DeviceRange) -> Option<u8> {
        let range = Some((range.start(), range.end()));
        let mut named = self.units.keys().copied();
        let ends = |held: Range<usize>| (held.start as u64, held.end as u64);
        named.find(|unit| self.bytes(*unit).map(ends) == range)
    }

    fn record(&self, of: &RecordIdentity) -> Option<Record> {
        let mut named = self.records.iter();
        named.find_map(|(record, (held, _))| (held == of).then_some(*record))
    }

    /// The record of the identity `of` where `held` is the extent that its fill took.
    fn record_on(&self, of: &RecordIdentity, held: Extent) -> Option<Record> {
        let record = self.record(of)?;
        (self.unit(held) == Some(self.records[&record].1)).then_some(record)
    }

    /// The record whose header starts `bytes`, the whole bytes of a record on `unit`'s extent: the one whose fill took
    /// the identity that the format's scan reads there, and for which the record format's own check, under a reader of
    /// session `reader`, takes that header as the one of an object's sole extent, whose index and payload offset are
    /// zero. What the scan reads in the header is no part of what the check expects.
    fn headed(
        &self,
        format: &ValidRecordConfig,
        reader: u64,
        unit: u8,
        bytes: &[u8],
    ) -> Option<Record> {
        let crc = Crc32c::detect();
        let ((_, len_units), _) = *self.units.get(&unit)?;
        let seen = claim_header(crc, format, bytes).ok()?.identity;
        let taken = |identity: &RecordIdentity| {
            let mut expected = ExpectedHeader {
                identity: *identity,
                reader,
                position: ExtentPosition {
                    index: 0,
                    offset: 0,
                },
                len_units,
                lengths: None,
            };
            if self.driver == Driver::OverlooksVersion {
                expected.identity.version = seen.version;
            }
            let own = expected.identity.session == expected.reader;
            let admitted = self.driver != Driver::ReadsOwnAlone || own;
            seen == *identity && admitted && verify_header(crc, format, bytes, &expected).is_ok()
        };
        let mut filled = self.records.iter();
        filled.find_map(|(record, (identity, _))| taken(identity).then_some(*record))
    }

    /// The record [`headed`](Self::headed) at the start of `unit`'s extent on the medium; `None` as well where no
    /// reservation has named the unit.
    fn header(&self, format: &ValidRecordConfig, reader: u64, unit: u8) -> Option<Record> {
        let medium = self.medium.borrow();
        self.headed(format, reader, unit, &medium[self.bytes(unit)?])
    }

    /// Whether the format's scan refuses `unit`'s extent and each byte of it is the zero that [`replay`] makes the
    /// medium with; `true` as well where no reservation has named the unit.
    fn untouched(&self, format: &ValidRecordConfig, unit: u8) -> bool {
        let medium = self.medium.borrow();
        self.bytes(unit).is_none_or(|bytes| {
            let bytes = &medium[bytes];
            let refused = claim_header(Crc32c::detect(), format, bytes).is_err();
            refused && bytes.iter().all(|byte| *byte == 0)
        })
    }

    /// Seals the header on `unit`'s extent again, every checksum of it true: where the driver overlooks the version,
    /// with the version one below the header's; where it seals another chunk length, with twice the storage's own; and
    /// else at the payload offset where the body begins, behind the four bytes of metadata.
    fn seal_again(&self, format: &ValidRecordConfig, unit: u8) -> Result<(), String> {
        let crc = Crc32c::detect();
        let bytes = self.bytes(unit).ok_or("no such unit")?;
        let record = &mut self.medium.borrow_mut()[bytes];
        let claimed = claim_header(crc, format, record).map_err(|error| format!("{error:?}"))?;
        let (mut layout, mut identity) = (claimed.layout, claimed.identity);
        let mut position = ExtentPosition::FIRST;
        match self.driver {
            Driver::OverlooksVersion => identity.version -= 1,
            Driver::SealsOtherChunkLength => {
                let chunk_len = 2 * format.chunk_len();
                let other = RecordConfig { chunk_len }.validate();
                let other = other.map_err(|error| format!("{error:?}"))?;
                layout = other.layout(layout.metadata_len(), layout.body_len());
            }
            _ => position.offset = 4,
        }
        let sealed = encode_header(crc, &layout, &identity, position, record);
        sealed.map(drop).map_err(|error| format!("{error:?}"))
    }

    /// The records of the checkpoint `named` as the slot reader loads them from the medium; `None` where the slot does
    /// not load whole, or an entry is another than the one its record's reservation took.
    fn checkpoint(&self, named: NamedCheckpoint) -> Option<BTreeSet<Record>> {
        let limits = load_limits(SLOTS);
        let entries = whole_entries(&layout(), named, limits, &self.medium.borrow())?;
        let record = |entry: CaptureEntry| {
            let [bits] = entry.extents[..] else {
                return None;
            };
            self.record_on(&identity_of(&entry), extent(ExtentLocator::from_bits(bits)))
        };
        entries.into_iter().map(record).collect()
    }

    /// The writes of the dead tenure that the device holds with no byte moved, each as the record whose header its
    /// command carries and the unit whose extent its range takes whole; `None` for a command that is no such write, one
    /// that ends short of the extent or past it included. The commands' buffers are readable for the reason that
    /// [`end_old`](Self::end_old) gives.
    fn old_writes(&self, format: &ValidRecordConfig, reader: u64) -> Option<BTreeSet<Queued>> {
        let Some(Dead { control, .. }) = &self.dead else {
            return Some(BTreeSet::new());
        };
        let capture = control.capture();
        let waiting = control.held().into_iter().filter(|command| !command.moved);
        let written = |token: CommandToken| {
            let mut ranges = captured_writes_from(&capture, 0);
            let (_, mut range) = ranges.find(|(submitted, _)| *submitted == token)?;
            if self.driver == Driver::OldReachesOn {
                let longer = range.byte_len() + IO_UNIT as u32;
                range = DeviceRange::new(range.start(), longer).ok()?;
            }
            let u = self.unit_at(range)?;
            let r = self.headed(format, reader, u, &control.submitted(token)?)?;
            Some(Queued { r, u })
        };
        waiting.map(|command| written(command.token)).collect()
    }

    /// The records that the store's coverage pages exclude, each by an entry of its key and of its one version; `None`
    /// where a page is saturated or holds another entry.
    fn excluded(&self) -> Option<BTreeSet<Record>> {
        let mut excluded = BTreeSet::new();
        for at in 0..record().pages.get() {
            let page = page(&self.store, at);
            if page.saturated {
                return None;
            }
            for (key, versions) in decode_entries(&page.entries)? {
                let ends = [versions.low(), versions.high()];
                let mut named = self.records.iter();
                excluded.insert(named.find_map(|(record, (held, _))| {
                    let same = held.key == key && ends == [CacheVersion(held.version); 2];
                    same.then_some(*record)
                })?);
            }
        }
        Some(excluded)
    }

    /// Ends the dead tenure's `write` at the device, which moves its bytes whole or, where the write is `lost`, none.
    /// The device must still hold each command of the write with no byte moved. The bytes are those that the fill
    /// submitted: the command table, dropped with the command in flight, leaves its buffer out of the pools, and the
    /// arena of [`replay`] stays mapped past the death.
    fn end_old(&self, write: Queued, lost: bool) -> Result<(), String> {
        let Dead { control, writes } = self.dead.as_ref().ok_or("no tenure died")?;
        let held = writes.iter().find(|(held, _)| *held == write);
        let (_, commands) = held.ok_or("the dead tenure left no such write")?;
        let held = control.held();
        let waits = |token| (held.iter()).any(|held| held.token == token && !held.moved);
        if !commands.iter().copied().all(waits) {
            return Err("the dead tenure's write has ended".into());
        }
        for command in commands {
            if lost {
                control.fault(*command, Fault::DropCommand);
            }
            if self.driver != Driver::OldHeld {
                control.release(*command);
            }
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
    /// The session that the attach took from the driver.
    session: u64,
    /// Whether the tenure stands behind the death.
    second: bool,
    /// Whether the storage admits a reservation: from the attach in the first tenure, and in the second from the
    /// driver's end of the hold on fills.
    admits: bool,
    /// The tenure's client of the store that holds the coverage pages.
    client: Client<Shared, MemLog>,
    /// The tenure's fence on the store's coverage pages, with the coverage it read there.
    fencing: Fencing,
    /// The record of an `Exclude` and the store's reply to its page write, until its `Ack` takes them.
    reply: Option<(Record, PageReply)>,
}

impl<'s, 'a> Tenure<'s, 'a> {
    /// Fences the store's coverage pages, then attaches `storage` over the world's medium: cold and live in the first
    /// tenure, and in the second warm from the checkpoint that the driver's own shard record names, under the coverage
    /// that its fence read, at the loaded stage with its replay begun.
    fn attach(
        world: &World,
        storage: &'s Storage<TestPlatform>,
        arena: &'a BufferArena<TestPlatform>,
        second: bool,
    ) -> Result<Self, String> {
        let session = session_at(3, u32::from(second));
        let mut client = client(&world.store);
        let fencing = Fencing::fenced(&mut client, &record(), &session, INTERVALS, FENCE_ROUNDS);
        let fencing = fencing.map_err(|error| format!("fence {error:?}"))?;
        let mut coverage = fencing.shared().ok_or("a tenure with no coverage")?.clone();
        if second && world.driver == Driver::CoversNothing {
            coverage = Arc::new(coverage.emptied());
        }
        let warm = second && world.driver != Driver::AttachesCold;
        let source = warm.then(|| {
            let record = ShardRecord {
                checkpoint: world.named,
                ..record()
            };
            WarmSource::new(&record, layout(), &session, &coverage)
        });
        let word = session.get();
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
            session: word,
            second,
            admits: !second,
            client,
            fencing,
            reply: None,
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
        if world.driver == Driver::RebuildsLocators {
            for slot in storage.pool().records() {
                let (start, len) = extent(slot.locator());
                let rebuilt = ExtentLocator::new(start, len);
                slot.set_locator(rebuilt.map_err(|error| format!("locator {error:?}"))?);
            }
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
                if self.open[open].fill.is_ready(&self.volume) {
                    return Err("land of a landed fill".into());
                }
                for command in &self.open[open].commands {
                    self.control.release(*command);
                }
                self.turn("the fill's write", |tenure| {
                    tenure.open[open].fill.is_ready(&tenure.volume)
                })?;
                let seals = match world.driver {
                    Driver::SealsBodyOffset => true,
                    Driver::OverlooksVersion => self.second,
                    _ => false,
                };
                if seals {
                    world.seal_again(&self.storage.record, write.u)?;
                }
                Ok(())
            }
            Step::Publish(record) => self.publish(world, record),
            Step::RequestExclude(record) => {
                world.observed.insert(record.printed(), "requested".into());
                Ok(())
            }
            Step::Exclude(record) => self.exclude(world, record),
            Step::Ack(record) => {
                let reply = self.reply.take().filter(|(of, _)| *of == record);
                let (_, reply) = reply.ok_or("ack of no page write")?;
                match self.fencing.cover_end(reply) {
                    Ok(Cover::Done) => {}
                    other => return Err(format!("ack {other:?}")),
                }
                world.observed.insert(record.printed(), "emitted".into());
                Ok(())
            }
            Step::LiveInvalidate(l) => {
                let ended = self.invalidate(world, l)?;
                world.feed.push(ended);
                Ok(())
            }
            // The floor is what the model's client observed, and nothing here stands for it.
            Step::FreshAck => Ok(()),
            Step::Replay => self.replay_next(world),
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
        // The model has no version; a slot whose version was never stored reads 0, and no generation is 0.
        let version = CacheVersion(u64::from(write.r.g));
        let fill = reserve_at(self.storage, &object, version, 4, bytes.len() - 4);
        let mut fill = fill.map_err(|error| format!("fill {error:?}"))?;
        let locator = self.storage.pool().records()[fill.id().slot_index()].locator();
        world.take(self.storage, write.u, locator)?;
        // The fill's session is the word that the driver handed to the attach, and the authority's has to be it.
        let next = u64::from(world.driver == Driver::ReadsNextSession);
        if self.volume.tenure_session() + next != self.session {
            return Err("session of the fill".into());
        }
        let identity = RecordIdentity {
            key: object,
            allocation: fill.id().record_tag(),
            session: self.session,
            version: version.0,
        };
        world.records.insert(write.r, (identity, write.u));
        let logged = self.control.logged();
        let received = fill.receive(&mut self.volume, &bytes, &mut ample_io());
        let commands = writes_logged_from(&self.control, logged);
        if commands.is_empty() {
            return Err("fill submitted no device write".into());
        }
        let progress = fill.progress(&self.volume);
        if received != Ok(bytes.len()) || progress.submitted_units != progress.len_units {
            return Err(format!("fill took {received:?}, {progress:?}"));
        }
        for command in &commands {
            self.control.hold(*command);
        }
        if let Driver::SealsAheadOfLanding | Driver::SealsOtherChunkLength = world.driver {
            let submitted = self.control.submitted(commands[0]);
            let unit = world.bytes(write.u).ok_or("no such unit")?;
            world.medium.borrow_mut()[unit].copy_from_slice(&submitted.ok_or("no such write")?);
            world.seal_again(&self.storage.record, write.u)?;
        }
        self.open.push(Open {
            write,
            fill,
            commands,
        });
        Ok(())
    }

    /// Publishes the open fill of `record`, then captures the storage's members and writes their checkpoint, whose
    /// failure panics in [`checkpointed`]. A pass bars a later one until it ends, so a behavior that publishes more than
    /// once ends each.
    fn publish(&mut self, world: &mut World, record: Record) -> Result<(), String> {
        let open = self.open.iter().position(|open| open.write.r == record);
        let open = self.open.remove(open.ok_or("publication of no open fill")?);
        let shard = self.volume.tenure().shard();
        let volume = &mut self.volume;
        let published = open.fill.publish(volume, DEADLINE, TRIES, &mut budget());
        published.map_err(|error| format!("publish {error:?}"))?;
        let (pass, _, named) = checkpointed(
            self.storage,
            volume,
            &self.control,
            shard,
            world.named,
            None,
        );
        if world.republishes {
            finish(self.storage, pass).map_err(|error| format!("capture's end {error:?}"))?;
        }
        world.named = Some(named);
        Ok(())
    }

    /// Invalidates label `l`'s key in the storage and returns the record whose binding that ended.
    fn invalidate(&self, world: &World, l: u8) -> Result<Record, String> {
        let object = key(l);
        let ended = self.storage.invalidate(&object, TRIES, &mut budget());
        let ended = ended.map_err(|error| format!("invalidation of label {l} {error:?}"))?;
        let removed = ended.removed.map(|(id, _)| id.record_tag());
        let mut named = world.records.iter();
        let named = named.find_map(|(record, (held, _))| {
            (held.key == object && Some(held.allocation) == removed).then_some(*record)
        });
        named.ok_or_else(|| "an invalidation that ended no record's binding".into())
    }

    /// Invalidates the key of `record`'s label in the storage, which must end the binding of `record`.
    fn end_binding(&self, world: &World, record: Record) -> Result<(), String> {
        match self.invalidate(world, record.l)? {
            ended if ended == record => Ok(()),
            ended => Err(format!("{record:?} was to end, and {ended:?} did")),
        }
    }

    /// Ends the binding of `record` and has the store commit the exclusion of its one version to its label's coverage
    /// page. The store's reply waits for the `Ack`.
    fn exclude(&mut self, world: &World, record: Record) -> Result<(), String> {
        self.end_binding(world, record)?;
        let version = CacheVersion(u64::from(record.g));
        let versions = Interval::new(version, version).expect("an interval of one version");
        let request = self.fencing.cover_begin(&[(key(record.l), versions)]);
        let request = request.map_err(|error| format!("exclude {error:?}"))?;
        let request = request.ok_or("exclude ahead of the tenure's fence")?;
        self.reply = Some((record, request.run(&mut self.client)));
        Ok(())
    }

    /// Delivers the feed's event at the next position again, where the feed holds one, and advances the applied position
    /// over it. An event that the storage refuses ends the step ahead of the advance.
    fn replay_next(&mut self, world: &World) -> Result<(), String> {
        let applied = self.applied();
        if let Some(event) = world.feed.get(applied as usize) {
            self.open_log()?;
            if world.driver != Driver::SkipsRedelivery {
                self.end_binding(world, *event)?;
            }
        }
        match self.storage.advance_coverage(applied + 1) {
            Ok(Advance::Advanced) => Ok(()),
            other => Err(format!("replay {other:?}")),
        }
    }

    /// Opens the tenure's suffix log by hand, at most once a tenure, with room for one block. The open ends the hold on
    /// fills too, since no load here keeps that hold past it.
    fn open_log(&mut self) -> Result<(), String> {
        let own = Suffix {
            session: self.volume.tenure_session(),
            start: 0,
            certified: 0,
            end: 1,
        };
        let identity = (Crc32c::detect(), self.volume.tenure().shard());
        let opened = self
            .storage
            .with_suffix(|log| log.open(identity, (SUFFIX.limits, &layout()), own, 0));
        match opened {
            Ok(true) => {
                self.admits = true;
                Ok(())
            }
            other => Err(format!("open of the suffix log {other:?}")),
        }
    }

    /// The open fills that are not ready: the model's `vol.queue`, which a `Crash` makes its `old.q`.
    fn unready(&self) -> impl Iterator<Item = &Open<'s, 'a>> {
        let open = self.open.iter();
        open.filter(|open| !open.fill.is_ready(&self.volume))
    }

    /// The death: the fills, the reservations and the volume drop, and the device keeps the commands it holds.
    fn die(self) -> Dead {
        let writes = self.unready();
        Dead {
            writes: writes
                .map(|open| (open.write, open.commands.clone()))
                .collect(),
            control: self.control.clone(),
        }
    }

    /// The identity and the locator that a lease on label `l`'s key and its slot name, where the storage grants one, and
    /// behind them those of the request that the volume's own conversion builds from that lease. `restored` states
    /// whether the checkpoint that the tenure loaded holds an entry of the label.
    fn binding(
        &self,
        driver: Driver,
        l: u8,
        restored: bool,
    ) -> Result<Option<[(RecordIdentity, ExtentLocator); 2]>, String> {
        let reader = self.storage.register();
        let mut reader = reader.map_err(|error| format!("registration {error:?}"))?;
        match lookup(&mut reader, &key(l), TRIES) {
            Ok(lease) => {
                let (pool, slot) = (self.storage.pool(), lease.id().slot_index());
                let mut leased = RecordIdentity {
                    key: *lease.key(),
                    allocation: lease.id().record_tag(),
                    session: pool.generations()[slot].load(Ordering::Relaxed),
                    version: pool.versions()[slot].load(Ordering::Relaxed),
                };
                let mut request = TestVolume::request(pool, lease.id(), lease.key());
                match driver {
                    Driver::AsksVersionAsSession => request.session = request.version,
                    Driver::LeasesNextVersion => leased.version += 1,
                    _ => {}
                }
                let asked = RecordIdentity {
                    key: request.key,
                    allocation: request.allocation,
                    session: request.session,
                    version: request.version,
                };
                let held = pool.records()[slot].locator();
                Ok(Some([(leased, held), (asked, request.locator)]))
            }
            Err(LookupError::Missing) => Ok(None),
            // A restored slot grants no lease below live.
            Err(LookupError::Contended) if restored && self.volume.readiness().below_live() => {
                Ok(None)
            }
            Err(error) => Err(format!("binding of label {l} {error:?}")),
        }
    }

    fn applied(&self) -> u64 {
        let words = self.storage.pool().journal_words();
        words.applied.load(Ordering::Relaxed)
    }

    /// The units of the reservations that the tenure keeps, each by the extent of its slot in the pool; `None` where a
    /// slot is no longer the reservation's filling one, or its extent is no named unit's.
    fn reserved_units(&self, world: &World) -> Option<BTreeSet<u8>> {
        let pool = self.storage.pool();
        let unit = |kept: &ExtentReservation<'_, TestPlatform>| {
            let id = kept.id();
            let held = extent(pool.records()[id.slot_index()].locator());
            let filling = describes(pool, SlotState::Filling, id);
            world.unit(held).filter(|_| filling)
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
    let written = world.named.map(|named| world.checkpoint(named));
    let restored = |l: u8| {
        let records = written.iter().flatten().flatten();
        records.into_iter().any(|record| record.l == l)
    };
    let mut granted = false;
    for (l, g) in (1..).zip(state.vol.index) {
        let bound = tenure.map_or(Ok(None), |t| t.binding(world.driver, l, restored(l)))?;
        granted |= bound.is_some();
        let named = (g != 0).then_some(Record { l, g });
        let records =
            bound.map(|of| of.map(|(identity, held)| world.record_on(&identity, extent(held))));
        // A label with a lease that the model does not bind, or with none that it binds, ends here as well.
        if records.map(|[_, asked]| asked) != named.map(Some) {
            return Err(format!("binding of label {l}"));
        }
        if records.map(|[leased, _]| leased) != named.map(Some) {
            return Err(format!("lease of label {l}"));
        }
        if bound.is_some_and(|[_, (_, held)]| held.record_end() != RECORD_END) {
            return Err(format!("record end of label {l}"));
        }
    }
    let unready = tenure.into_iter().flat_map(Tenure::unready);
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
    // A live tenure reads a record under its own session, and no other tenure reads one. That session is the word that
    // the driver handed to the attach, and the volume's own has to be it. Where no tenure is live, with no volume
    // attached or the second tenure's below live, the session is the first tenure's, the last that was.
    let live = tenure.filter(|tenure| tenure.volume.readiness() == Readiness::Live);
    let reader = live.map_or(world.first, |tenure| tenure.session);
    if live.is_some_and(|tenure| tenure.volume.session() != reader) {
        return Err("session of the live tenure".into());
    }
    for (unit, held) in (1..).zip(state.per.media) {
        let stands = match held {
            Record { l: 0, g: 0 } => world.untouched(format, unit),
            held => world.header(format, reader, unit) == Some(held),
        };
        if !stands {
            return Err(format!("header of unit {unit}"));
        }
    }
    let named = (!state.per.roots.is_empty()).then_some(&state.per.roots);
    if written.as_ref().map(Option::as_ref) != named.map(Some) {
        return Err("checkpoint entries".into());
    }
    if world.old_writes(format, reader).as_ref() != Some(&state.old.q) {
        return Err("old writes".into());
    }
    if world.excluded().as_ref() != Some(&state.excl) {
        return Err("exclusions".into());
    }
    if state.obs != world.observed {
        return Err("observations".into());
    }
    let feed = (1..).zip(&world.feed).map(|(at, r)| Event { r: *r, at });
    if feed.collect::<BTreeSet<_>>() != state.fresh.feed || world.feed.len() != state.fresh.top {
        return Err("feed events".into());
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
/// ahead of any step, and a failure inside a shared fixture panics.
fn replay(json: &str, recipe: &[&str], driver: Driver) -> Result<(), String> {
    let (first, path) = parsed(json, recipe)?;
    let publications = path
        .iter()
        .filter(|(step, _)| matches!(step, Step::Publish(_)));
    let republishes = publications.count() > 1;
    let _planted = (driver == Driver::HoldSkipsRestore).then(Planted::arm);
    let arena = arena_on(TestPlatform::heap(4096));
    let mut world = World {
        driver,
        medium: media(MEDIA),
        first: 0,
        records: BTreeMap::new(),
        units: BTreeMap::new(),
        named: None,
        republishes,
        dead: None,
        store: seeded(),
        // The labels and the generations of `tla/Recovery.cfg`.
        observed: (1..=2)
            .flat_map(|l| (1..=3).map(move |g| Record { l, g }))
            .map(|record| (record.printed(), "none".into()))
            .collect(),
        feed: Vec::new(),
    };
    let mut path = (1..).zip(path);
    inline(|| {
        for second in [false, true] {
            let storage = storage(1);
            let format = storage.record;
            let mut tenure = None;
            if !second {
                let attached = Tenure::attach(&world, &storage, &arena, second)?;
                world.first = attached.session;
                tenure = Some(attached);
                agree(&world, &format, tenure.as_ref(), &first)
                    .map_err(|error| format!("state 0: {error}"))?;
            }
            for (n, (step, state)) in path.by_ref() {
                let at = |error: String| format!("state {n}: {error}");
                match step {
                    Step::Crash => {
                        world.dead = tenure.map(Tenure::die);
                        drop(storage);
                        agree(&world, &format, None, &state).map_err(at)?;
                        break;
                    }
                    Step::OldLand(write) => world.end_old(write, false).map_err(at)?,
                    Step::OldDrop(write) => world.end_old(write, true).map_err(at)?,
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

/// Each committed behavior replays with every compared value equal at its initial state and after each of its steps, 47
/// together.
#[test]
fn committed_recovery_behaviors_replay() {
    for (name, json, recipe) in [
        RECOVER_REUSE,
        OLD_LAND,
        OLD_DROP_REFILL,
        EXCLUDE_ACK,
        INVALIDATE_REDELIVER,
    ] {
        let replayed = replay(json, recipe, Driver::Faithful);
        replayed.unwrap_or_else(|error| panic!("{name}: {error}"));
    }
}

/// A driver that departs from the model in one call fails at the state where the departure shows: the unit that an old
/// landing leaves empty, and the old write that a drop leaves waiting, where the device still holds the write's
/// commands at its tick; the phase of a second tenure that attached cold and so is live at `begin_replay`,
/// or, where `Recover` makes the attach, the label it does not restore; the extent that a reservation takes from
/// under a restored entry where the warm load's hold restores none; the label that a second tenure serves again where its
/// warm source takes no coverage from the store; and the one it serves again where the position advances over an
/// invalidation that was not delivered again. Either of these two serves the record that it held ahead of the death: the
/// behavior agrees whole where its last state binds the label to that record.
///
/// Ten wrong forms are put into what the replay reads or into how it checks a header, each of them one that none of
/// its other comparisons shows: a command of the dead tenure that runs one unit past its fill's extent, at the death
/// that leaves it to the device; a landed header with true checksums that names the body's payload offset, which the
/// format's scan claims and its check refuses, at its landing; the same header on the fill's unit ahead of the landing,
/// where the model holds the unit empty, at the fill; a whole header there of twice the storage's own chunk length, with
/// true checksums, which the scan does not claim, at the fill as well; a check that takes no header of another tenure
/// than the reader's, at the recovery, behind which the second tenure reads the first one's record; a header with true
/// checksums and the version one below its fill's, under a check that overlooks the version, at the landing behind the
/// recovery; a request that names the version in the place of the session, at the first lease; a leased slot that names
/// the version one above its fill's beside a right request, at the first lease as well; a restored locator without its
/// tail, whose read asks for the whole unit, at the first lease behind the recovery; and the authority's session word
/// read at a fill as one above the word that the attach was given, at the first fill.
#[test]
fn a_driver_that_departs_from_the_model_fails_at_its_state() {
    for ((name, json, recipe), driver, error) in [
        (OLD_LAND, Driver::OldHeld, "state 6: header of unit 2"),
        (OLD_DROP_REFILL, Driver::OldHeld, "state 6: old writes"),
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
        (
            EXCLUDE_ACK,
            Driver::CoversNothing,
            "state 11: binding of label 2",
        ),
        (
            INVALIDATE_REDELIVER,
            Driver::SkipsRedelivery,
            "state 11: binding of label 2",
        ),
        (OLD_LAND, Driver::OldReachesOn, "state 5: old writes"),
        (
            RECOVER_REUSE,
            Driver::SealsBodyOffset,
            "state 2: header of unit 1",
        ),
        (
            RECOVER_REUSE,
            Driver::SealsAheadOfLanding,
            "state 1: header of unit 1",
        ),
        (
            RECOVER_REUSE,
            Driver::SealsOtherChunkLength,
            "state 1: header of unit 1",
        ),
        (
            RECOVER_REUSE,
            Driver::ReadsOwnAlone,
            "state 6: header of unit 1",
        ),
        (
            OLD_DROP_REFILL,
            Driver::OverlooksVersion,
            "state 10: header of unit 2",
        ),
        (
            RECOVER_REUSE,
            Driver::AsksVersionAsSession,
            "state 3: binding of label 1",
        ),
        (
            RECOVER_REUSE,
            Driver::LeasesNextVersion,
            "state 3: lease of label 1",
        ),
        (
            RECOVER_REUSE,
            Driver::RebuildsLocators,
            "state 6: record end of label 1",
        ),
        (
            RECOVER_REUSE,
            Driver::ReadsNextSession,
            "state 1: session of the fill",
        ),
    ] {
        let failed = replay(json, recipe, driver).unwrap_err();
        assert_eq!(failed, error, "{name} under {driver:?}");
    }
    for ((name, json, recipe), driver) in [
        (EXCLUDE_ACK, Driver::CoversNothing),
        (INVALIDATE_REDELIVER, Driver::SkipsRedelivery),
    ] {
        let served = restated(json, |fixture| {
            state(fixture, 11)["vol"]["index"] = json!([1, 2]);
        });
        let served = replay(&served, recipe, driver);
        assert_eq!(served, Ok(()), "{name}: label 2 serves its old record");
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

/// The behavior `json` with `edit` applied to it and the two ends of each printed action taken again from the numbered
/// states beside it, so that an edit of a state reaches the replay and is no edge that [`parsed`] refuses.
fn restated(json: &str, edit: impl FnOnce(&mut Value)) -> String {
    altered(json, |fixture| {
        edit(fixture);
        let states = printed(fixture, "state").clone();
        let actions = printed(fixture, "action").as_array_mut().unwrap();
        for (n, action) in actions.iter_mut().enumerate() {
            action[0] = states[n].clone();
            action[2] = states[n + 1].clone();
        }
    })
}

/// Each edit of one recorded state, made alone, fails its behavior at that state on the component it changes. The first
/// of the checkpoint's is at a state that neither `Publish` nor `Recover` gives, and the second puts another entry in
/// the place of the recorded one; the second of the old writes puts back the write that `OldDrop` took out. The second
/// of the open fills gives the fill of that state another generation, and the second of the headers gives an empty unit
/// a label. The exclusion is taken out behind the death, its acknowledgment is put ahead of the fencing's `Done`, the
/// feed's event gives its label another generation, and the feed's last position is lowered behind the death.
#[test]
fn an_altered_recovery_behavior_fails_at_the_state_it_changes() {
    type Edit = fn(&mut Value);
    let rows: [(Committed, &str, Edit); 16] = [
        (RECOVER_REUSE, "state 3: binding of label 1", |fixture| {
            state(fixture, 3)["vol"]["index"] = json!([0, 0]);
        }),
        (OLD_DROP_REFILL, "state 3: open fills", |fixture| {
            state(fixture, 3)["vol"]["queue"] = json!([]);
        }),
        (OLD_DROP_REFILL, "state 9: open fills", |fixture| {
            state(fixture, 9)["vol"]["queue"] = json!([{ "r": { "l": 2, "g": 2 }, "u": 2 }]);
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
        (OLD_LAND, "state 5: header of unit 2", |fixture| {
            state(fixture, 5)["per"]["media"][1] = json!({ "l": 2, "g": 0 });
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
        (EXCLUDE_ACK, "state 10: exclusions", |fixture| {
            state(fixture, 10)["excl"] = json!([]);
        }),
        (EXCLUDE_ACK, "state 8: observations", |fixture| {
            state(fixture, 8)["obs"]["[l |-> 2, g |-> 2]"] = json!("emitted");
        }),
        (INVALIDATE_REDELIVER, "state 7: feed events", |fixture| {
            state(fixture, 7)["fresh"]["feed"][0]["r"]["g"] = json!(1);
        }),
        (INVALIDATE_REDELIVER, "state 9: feed events", |fixture| {
            state(fixture, 9)["fresh"]["top"] = json!(0);
        }),
    ];
    for ((_, json, recipe), error, edit) in rows {
        let failed = replay(&restated(json, edit), recipe, Driver::Faithful).unwrap_err();
        assert_eq!(failed, error);
    }
}

/// A behavior pinned to another text of the model, one whose head states another step count or whose states are not one
/// more, and one whose recipe or whose printed action is another are refused by name, ahead of any step; so are a state
/// and an action that count another step, a file that ends a step early in each of its parts, and the first seven steps
/// of another behavior. The edits of the head alone are made on the files of the exclusion and of the invalidation too.
///
/// So is a printed action one of whose ends is another state than the numbered one beside it: the sixth action of a
/// behavior whose state 6 fills unit 2 ends with that unit empty, as an old write's drop would leave it, or the seventh
/// begins so.
///
/// So is a text whose numbered state 6 names `at` twice, and one where an action's end names twice a member of `per` that
/// the replay does not read. Each last value is the true one, so the text passes where the last one counts.
#[test]
fn a_recovery_behavior_of_another_model_text_step_count_or_recipe_is_refused() {
    type Edit = fn(&mut Value);
    let of_head: [(&str, Edit); 3] = [
        ("fixture model digest", |fixture| {
            fixture["model_sha256"] = json!("0".repeat(64));
        }),
        ("fixture steps", |fixture| fixture["steps"] = json!(6)),
        ("fixture recipe", |fixture| {
            fixture["recipe"][6] = json!("Reuse(1)");
        }),
    ];
    let of_seven_steps: [(&str, Edit); 7] = [
        ("fixture steps", |fixture| {
            printed(fixture, "state").as_array_mut().unwrap().pop();
        }),
        ("fixture steps", |fixture| {
            fixture["steps"] = json!(6);
            fixture["recipe"].as_array_mut().unwrap().pop();
            printed(fixture, "action").as_array_mut().unwrap().pop();
            printed(fixture, "state").as_array_mut().unwrap().pop();
        }),
        ("fixture steps", |fixture| {
            state(fixture, 3)["at"] = json!(4);
        }),
        ("fixture recipe", |fixture| {
            printed(fixture, "action")[4][1]["name"] = json!("TakeRecover");
        }),
        ("fixture recipe", |fixture| {
            printed(fixture, "action")[4][1]["name"] = json!("TakeExhaust");
        }),
        ("fixture recipe", |fixture| {
            printed(fixture, "action")[4][1]["context"]["n"] = json!(6);
        }),
        ("fixture recipe", |fixture| {
            *fixture = serde_json::from_str(OLD_LAND.1).unwrap();
            fixture["steps"] = json!(7);
            fixture["recipe"].as_array_mut().unwrap().pop();
            printed(fixture, "action").as_array_mut().unwrap().pop();
            printed(fixture, "state").as_array_mut().unwrap().pop();
        }),
    ];
    let of_an_edge: [(&str, Edit); 2] = [
        ("fixture edge into state 6", |fixture| {
            printed(fixture, "action")[5][2][1]["per"]["media"][1] = json!({ "l": 0, "g": 0 });
        }),
        ("fixture edge into state 7", |fixture| {
            printed(fixture, "action")[6][0][1]["per"]["media"][1] = json!({ "l": 0, "g": 0 });
        }),
    ];
    for ((name, json, recipe), edits) in [
        (RECOVER_REUSE, &of_head[..]),
        (RECOVER_REUSE, &of_seven_steps[..]),
        (EXCLUDE_ACK, &of_head[..]),
        (INVALIDATE_REDELIVER, &of_head[..]),
        (OLD_LAND, &of_an_edge[..]),
        (EXCLUDE_ACK, &of_an_edge[..]),
        (INVALIDATE_REDELIVER, &of_an_edge[..]),
    ] {
        for (error, edit) in edits {
            let refused = replay(&altered(json, *edit), recipe, Driver::Faithful);
            assert_eq!(refused.unwrap_err(), *error, "{name}");
        }
    }
    let (_, json, recipe) = RECOVER_REUSE;
    for (around, twice, error) in [
        (
            json.rsplit_once(r#""at":6,"#),
            r#""at":5,"at":6,"#,
            "fixture json: fixture member at repeated",
        ),
        (
            json.split_once(r#""next":1"#),
            r#""next":0,"next":1"#,
            "fixture json: fixture member next repeated",
        ),
    ] {
        let (ahead, behind) = around.unwrap();
        let json = format!("{ahead}{twice}{behind}");
        let refused = replay(&json, recipe, Driver::Faithful).unwrap_err();
        assert!(refused.starts_with(error), "{refused}");
    }
}

/// A step that repeats the one ahead of it is refused at its own state where the write it names has left its queue: an
/// old landing, an old drop and a landing. A second death ends the replay's tenures, and the step behind it is named
/// as not reached. The model takes none of these steps.
#[test]
fn a_repeated_step_is_refused_and_a_step_behind_a_second_death_is_named() {
    for ((name, json, recipe), n, error) in [
        (OLD_LAND, 7, "state 7: the dead tenure's write has ended"),
        (
            OLD_DROP_REFILL,
            7,
            "state 7: the dead tenure's write has ended",
        ),
        (RECOVER_REUSE, 3, "state 3: land of a landed fill"),
        (RECOVER_REUSE, 5, "state 6: not reached"),
    ] {
        let mut recipe = recipe.to_vec();
        recipe[n - 1] = recipe[n - 2];
        let json = restated(json, |fixture| {
            fixture["recipe"] = json!(recipe);
            let actions = printed(fixture, "action");
            actions[n - 1] = actions[n - 2].clone();
            actions[n - 1][1]["context"]["n"] = json!(n);
            let states = printed(fixture, "state");
            states[n] = states[n - 1].clone();
            states[n][1]["at"] = json!(n);
        });
        let refused = replay(&json, &recipe, Driver::Faithful).unwrap_err();
        assert_eq!(refused, error, "{name}");
    }
}
