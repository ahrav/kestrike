//! Replays four committed traces of the saturation model against the suffix log's bounds and the checkpoint's
//! possibly-named set.
//!
//! # The driver
//!
//! | Model step | Calls |
//! | --- | --- |
//! | `recordSuffix(r)` | `open_suffix_under_refused_bounds` with a reservation step of `r` and no loaded end |
//! | `appendBlock` | `SuffixLog::append` and `SuffixLog::seal_cut` |
//! | `written` | the take of the log's front block and `SuffixLog::written` |
//! | `extend(end)` | `suffix_step_under_refused_bounds` with the step from the head to `end` |
//! | `publish(c)` | `suffix_step_under_refused_bounds` with a step of 0, which certifies the durable end where it is due and hands the log the settled floor |
//! | `reserve(k)` | a capture pass over the storage and `StagedCheckpoint::new` |
//! | `writeUnit(k)` | `admits` of the set, or beside a step of its copy, then each unit's write and read-back |
//! | `abandonStage(k)` | `StagedCheckpoint::abandon` |
//! | `submit(k)` | `Storage::cut_intact`, the pass's proof; the Publish itself is made at the next step |
//! | `send(k)` | `publish`, whose write the store double holds and answers unknown |
//! | `abandonPending(k)` | `publish`, which the client refuses ahead of any request |
//! | `commit(k)` | the double's `release` of that one write |
//! | `settle` | `publish` of the same stage over a new read, the exact retry |
//! | `settleByWrite` | `confirm` |
//! | `stepOut` | `UnitTerms::from` the set |
//! | `stepEnd` | `certify` at the durable end: acknowledged, refused ahead of any request, or committed and unknown |
//! | `stray(-1)` | `PossiblyNamed::stray`, `SuffixLog::strayed` and `UnitTerms::stray` |
//! | `takeover` | `Client::designate` and `Client::take_over`, then a storage, a client, a set and a log of the successor |
//!
//! A pass seals its cut where it starts, so a `publish(c)` takes the cut of the pass whose `reserve` stood at head `c`.
//! The driver keeps the set in hand while a suffix step is out, where the owner's duties give it to the store lane.
//!
//! # The lenses
//!
//! - One `publish` call ends the stage's reservation, records the write in the set and hands it to the client, which
//!   sends it at `send` and refuses it ahead of a request at `abandonPending`. At a `submitted` state the set still
//!   holds the reservation. The replay compares that; the word `submitted`, and that `again` is false there, are the
//!   driver's.
//! - A Publish that commits a new cut moves the stored record ahead of the model's log part, which follows at
//!   `publish(c)`. So the floor is the one that the last step of the log part read, and the record's own suffix, its
//!   chain and its reserved end are those of the record that this step or the last own write of the chain left. At each
//!   `publish(c)` they are read afresh.
//! - In these traces no log stands open while the record holds no suffix of the tenure, so the log's reserved end, its
//!   capacity and its ring are compared from the open on.

use std::collections::BTreeSet;

use serde_json::{Value, json};

use super::*;
use crate::failover::records::Record as _;
use crate::replay_trace::{self, edited, fixtures, n, opened};
use crate::storage::Storage;
use crate::storage::recovery::suffix::{FLOORLESS, NO_QUEUE, SuffixLog, SuffixRefusal};
use crate::storage::recovery::suffix_tests::take;
use crate::storage::store::Write;
use crate::storage::store_tests::{SPARE, other_namespace};
use crate::storage::test_platform::TestPlatform;

const FIXTURES: [(&str, &str); 4] =
    fixtures!["saturation_replay_fixtures"; "log", "slots", "settledByWrite", "stopped"];
const RECIPES: [&str; 4] = [
    concat!(
        "reserve(0) writeUnit(0) submit(0) send(0) commit(0) settle ",
        "recordSuffix(1) appendBlock appendBlock extend(2) appendBlock written ",
        "reserve(1) appendBlock written writeUnit(1) submit(1) send(1) commit(1) settle publish(1) ",
        "reserve(0) extend(3) appendBlock written writeUnit(0) submit(0) send(0) commit(0) settle publish(2) ",
        "takeover appendBlock recordSuffix(1) takeover recordSuffix(1) ",
        "reserve(1) writeUnit(1) submit(1) send(1) commit(1) settle publish(4) recordSuffix(2) ",
        "appendBlock reserve(0) writeUnit(0) submit(0) send(0) commit(0) settle publish(5)"
    ),
    concat!(
        "reserve(0) writeUnit(0) submit(0) send(0) commit(0) settle recordSuffix(1) ",
        "reserve(1) writeUnit(1) submit(1) abandonPending(1) ",
        "reserve(1) writeUnit(1) submit(1) send(1) ",
        "reserve(2) writeUnit(2) abandonStage(2) reserve(2) ",
        "stepOut stepEnd stepOut writeUnit(2) stray(-1) stepEnd ",
        "abandonStage(2) reserve(2) stepOut stepEnd takeover"
    ),
    "reserve(0) writeUnit(0) submit(0) send(0) settleByWrite",
    concat!(
        "reserve(0) writeUnit(0) submit(0) send(0) commit(0) settle ",
        "recordSuffix(2) appendBlock written stray(-1) ",
        "reserve(1) writeUnit(1) submit(1) send(1) commit(1) settle publish(1)"
    ),
];
/// The model's `step`.
const STEP: &str = "  action step = any {
    nondet r = 1.to(J).oneOf() recordSuffix(r),
    nondet end = 0.to(LMAX + J).oneOf() extend(end),
    appendBlock,
    written,
    nondet c = LSNS.oneOf() publish(c),
    nondet k = SLOTS.oneOf() reserve(k),
    nondet k = SLOTS.oneOf() writeUnit(k),
    nondet k = SLOTS.oneOf() abandonStage(k),
    nondet k = SLOTS.oneOf() submit(k),
    nondet k = SLOTS.oneOf() send(k),
    nondet k = SLOTS.oneOf() commit(k),
    settle,
    settleByWrite,
    stepOut,
    stepEnd,
    nondet k = SLOTS.oneOf() abandonPending(k),
    nondet k = SLOTS.union(Set(-1)).oneOf() stray(k),
    takeover,
  }";
/// How many steps of the recipes, which the replay holds to those of the traces, take each alternative of [`STEP`].
const TAKEN: [(&str, usize); 18] = [
    ("recordSuffix", 6),
    ("extend", 2),
    ("appendBlock", 8),
    ("written", 4),
    ("publish", 5),
    ("reserve", 14),
    ("writeUnit", 13),
    ("abandonStage", 2),
    ("submit", 11),
    ("send", 10),
    ("commit", 8),
    ("settle", 8),
    ("settleByWrite", 1),
    ("stepOut", 3),
    ("stepEnd", 3),
    ("abandonPending", 1),
    ("stray", 2),
    ("takeover", 3),
];
/// The members of the model's two records that the replay compares at no state: the code holds no end of the ring
/// and no attempt that can still land, and it lists the slots that a unit write reached nowhere.
const LEFT: [&str; 4] = ["exposed", "late", "stop", "wrote"];
const MODEL: &[u8] = include_bytes!("../../../../quint/saturation.qnt");
const EV: &str = "saturationCase::saturation::ev";
const LOG: &str = "saturationCase::saturation::log";
const SLOTS: &str = "saturationCase::saturation::slots";
const PRIOR: &str = "saturationCase::saturation::prior";
/// The model's `J` and `QUEUE`.
const J: u64 = 2;
const QUEUE: usize = 1;

/// How the replay runs: as the module doc says, or with the one departure a control makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fault {
    None,
    /// The driver takes a `written` and tells the log nothing.
    WrittenDropped,
    /// The driver takes an `extend` and runs no store step.
    ExtendDropped,
    /// The driver takes an `extend` to the stored record alone, and the log does not learn it.
    ExtendUntold,
    /// A unit write asks for the stage's reservation, and not whether the slot is in its second use behind a stray.
    FlagsUnasked,
    /// A stray beside a suffix step reaches the set and the log, and not the copy that the step left.
    CopyUntold,
    /// The log's capacity drops the floor and, on a turning ring, the durable end, at a store step whose settled floor
    /// stands above the durable end.
    RoomOverSent,
    /// The log's capacity drops the floor and, on a turning ring, the durable end.
    FloorIgnored,
    /// A `settle` takes its success from the read alone and sends no write.
    SettledUnsent,
    /// The log's append ignores the queue's bound.
    QueueIgnored,
    /// A defect planted in the checkpoint module.
    Planted(Plant),
}

/// One tenure's steps over the store double, and what the driver holds of them.
struct Driver {
    fault: Fault,
    store: Shared,
    client: Client<Shared, MemLog>,
    storage: Storage<TestPlatform>,
    possible: PossiblyNamed,
    own: Target,
    /// The record that the last step of the log part or the last own write of the chain left, and the settled floor that
    /// the last step of the log part read there.
    record: ShardRecord,
    floor: Option<u64>,
    /// The stage from its reservation to its Publish, and from its `submit` on the proof of its pass.
    stage: Option<StagedCheckpoint>,
    proof: Option<CutIntact>,
    /// The stage and the proof of the last Publish that was sent.
    sent: Option<(StagedCheckpoint, CutIntact)>,
    /// The copy that a suffix step left of the set, while the step is out.
    terms: Option<UnitTerms>,
}

/// The model's three slots and two delta blocks.
fn replay_layout() -> Layout {
    let slots = layout(2);
    Layout {
        units: slots.units + J,
        ..slots
    }
}

/// A storage attached under the tenure of `session` and the replay's layout, whose log never opened.
fn storage(session: u64) -> Storage<TestPlatform> {
    use crate::storage::publish_tests::{PAGE, index_config, storage_config, storage_from};
    let mut config = storage_config(4);
    crate::storage::owner_fixture::grow_prefix(&mut config.volume, replay_layout().units);
    let index = index_config(&[4], (1, 1), 2);
    let storage = storage_from(&config, &index, TestPlatform::heap(PAGE));
    storage.set_attached_layout(replay_layout()).unwrap();
    storage.set_attached_pair((shard(), session)).unwrap();
    storage.set_block_write(BlockWrite::Atomic).unwrap();
    storage
}

/// The model's queue as the log's, with every other limit out of the traces' reach.
fn bounds(step: u64, margin: u64) -> SuffixBounds {
    SuffixBounds {
        limits: SuffixLimits {
            flush_ns: 0,
            queue_blocks: QUEUE,
            oldest_ns: 1 << 40,
            uncertified: 1 << 40,
            rest_ns: 0,
        },
        step,
        margin,
    }
}

/// The refusal of `answer` as the replay's error.
fn answered<T>(answer: Result<T, impl std::fmt::Debug>) -> Result<T, String> {
    answer.map_err(|refused| format!("{refused:?}"))
}

impl Driver {
    /// The model's initial state: a tenure that wrote nothing, over a record that names no checkpoint.
    fn new(fault: Fault) -> Self {
        let store = seeded();
        let mut client = client(&store);
        let record = *read(&mut client).value();
        let layout = replay_layout();
        let possible = PossiblyNamed::new((shard(), SESSION), layout, None).drained(true);
        Self {
            fault,
            store,
            client,
            storage: storage(SESSION),
            own: own(),
            floor: settled_floor(&possible, &record),
            possible,
            record,
            stage: None,
            proof: None,
            sent: None,
            terms: None,
        }
    }

    fn log<T>(&self, run: impl FnOnce(&mut SuffixLog) -> T) -> T {
        let ran = self.storage.with_suffix(run);
        ran.expect("the replay's one thread finds the capture mutex free")
    }

    /// Takes `read` as the record that a step of the log part left.
    fn left(&mut self, read: &Read<ShardRecord>) {
        self.record = *read.value();
        self.floor = settled_floor(&self.possible, read.value());
    }

    fn record_suffix(&mut self, step: u64) -> Result<&'static str, String> {
        let held = read(&mut self.client);
        let (client, possible) = (&mut self.client, &mut self.possible);
        let log = (&self.storage, &[][..]);
        let bounds = bounds(step, 0);
        let opened =
            open_suffix_under_refused_bounds(client, possible, (held, self.own), log, bounds).0;
        match opened {
            Ok((read, true)) => self.left(&read),
            Err(WriteRefused::Chain) => {
                self.record = stored(&self.store).1;
                return Ok("refusedChain");
            }
            opened => return Err(format!("{:?}", opened.map(|(_, opened)| opened))),
        }
        Ok("recordSuffix")
    }

    fn append(&mut self) -> Result<&'static str, String> {
        let record = Record::Insert(entry(0, 2, 0));
        match self.log(|log| log.append(0, &record).map(|_| log.seal_cut())) {
            Ok(_) => Ok("append"),
            Err(SuffixRefusal::Closed) => Ok("refusedClosed"),
            Err(SuffixRefusal::Reserved) => Ok("refusedReserved"),
            Err(SuffixRefusal::Queue) => Ok("refusedQueue"),
            Err(refused) => Err(format!("{refused:?}")),
        }
    }

    /// The owner's store step under the reservation step `step`, which hands the log the settled floor and records an
    /// end above the reserved one where `step` blocks past the head reach one.
    fn store_step(&mut self, step: u64) -> Result<(), String> {
        let held = read(&mut self.client);
        if self.fault == Fault::RoomOverSent {
            let floor = settled_floor(&self.possible, held.value());
            FLOORLESS.set(floor > Some(self.log(|log| log.durable())));
        }
        let (client, possible) = (&mut self.client, &mut self.possible);
        let (storage, bounds) = (&self.storage, bounds(step, J));
        let held = (held, self.own);
        let read = suffix_step_under_refused_bounds(client, possible, held, storage, bounds).0;
        self.left(&answered(read)?);
        Ok(())
    }

    /// Runs a pass over the storage, which seals its cut at the log's head, and stages it in the slot that the set gives.
    /// The start's word that a slot is free is a hint, so the pass takes it and the set decides.
    fn reserve(&mut self, slot: i64) -> Result<&'static str, String> {
        let started = self.storage.start_capture(4, true, 4);
        let capture = answered(started)?;
        let captured = drain(&self.storage);
        let (shard, session) = tenure_of(&self.possible);
        let checkpoint = Checkpoint {
            shard,
            session,
            capture,
        };
        let seal = (Crc32c::detect(), BlockWrite::Atomic);
        let cut = (checkpoint, &captured[..]);
        let staged =
            StagedCheckpoint::new(seal, &mut self.possible, cut, &EngineBudget::unlimited());
        const NO_SLOT: StageRefusal =
            StageRefusal::Reserve(ReserveRefusal::Placement(PlacementRefusal::NoFreeSlot));
        match staged {
            Ok(stage) if i64::from(stage.slot()) == slot => self.stage = Some(stage),
            Err(NO_SLOT) => {
                self.end_pass();
                return Ok("refusedSlot");
            }
            staged => return Err(format!("{:?}", staged.map(|stage| stage.slot()))),
        }
        Ok("reserve")
    }

    /// Ends the storage's pass, whose stage ended or was never made.
    fn end_pass(&self) {
        self.storage.pool().capture_lock().unwrap().finish();
    }

    /// Writes each unit of the stage where the set, or beside a step the step's copy of it, admits the stage.
    fn write_unit(&mut self) -> Result<(), String> {
        let mut stage = self.stage.take().ok_or("no stage")?;
        if !self.admits(&stage) {
            return Err("not admitted".into());
        }
        let layout = self.possible.layout();
        let mut image = vec![0; layout.units as usize * IO_UNIT];
        land(layout, &mut stage, &mut image);
        stage.returned();
        self.stage = Some(stage);
        Ok(())
    }

    /// Whether a unit of `stage` may be written: the set's answer, or beside a step that of the step's copy.
    fn admits(&self, stage: &StagedCheckpoint) -> bool {
        match &self.terms {
            _ if self.fault == Fault::FlagsUnasked => self.possible.holds_stage(stage),
            Some(copy) => copy.admits(stage),
            None => self.possible.admits(stage),
        }
    }

    /// Records the reserved end `end` and tells the log nothing.
    fn extend_untold(&mut self, end: u64) -> Result<(), String> {
        let held = read(&mut self.client);
        let own = own_last(held.value(), tenure_of(&self.possible).1).ok_or("no suffix")?;
        let (client, possible) = (&mut self.client, &mut self.possible);
        let raised = reserve_unbound(client, possible, (&held, self.own), Suffix { end, ..own });
        self.left(&answered(raised)?);
        Ok(())
    }

    /// Runs `write` over a client of its own while the store shows another namespace, so that client refuses the write
    /// ahead of any request and is withdrawn. The tenure's client makes no call in between, and the store shows its own
    /// namespace again ahead of that client's next one.
    fn unsent(
        &mut self,
        write: impl FnOnce(
            &mut Client<Shared, MemLog>,
            &mut PossiblyNamed,
            &Read<ShardRecord>,
        ) -> Result<Read<ShardRecord>, WriteRefused>,
    ) -> Result<Read<ShardRecord>, WriteRefused> {
        let mut other = client(&self.store);
        let held = read(&mut other);
        let own = std::mem::replace(&mut self.store.0.borrow_mut().namespace, other_namespace());
        let refused = write(&mut other, &mut self.possible, &held);
        self.store.0.borrow_mut().namespace = own;
        refused
    }

    /// Publishes the submitted stage: over the hold of the store double, or where `sent` is false through
    /// [`unsent`](Self::unsent).
    fn publish(&mut self, sent: bool) -> Result<(), String> {
        let staged = self.stage.take().zip(self.proof.take());
        let (mut stage, proof) = staged.ok_or("no submitted stage")?;
        let (own, epoch) = (self.own, self.storage.capture_epoch());
        let mut write = |client: &mut _, possible: &mut _, held: &Read<ShardRecord>| {
            let tenure = (own, held.value().checkpoint);
            publish(client, possible, held, tenure, (&proof, epoch), &mut stage)
        };
        let (refused, expected) = match sent {
            true => {
                let held = read(&mut self.client);
                self.store.schedule(Arm::Hold);
                let refused = write(&mut self.client, &mut self.possible, &held);
                (refused, StoreError::Unknown)
            }
            false => (self.unsent(write), StoreError::Namespace),
        };
        if refused.as_ref().err() != Some(&WriteRefused::Store(expected)) {
            return Err(format!("{:?}", refused.map(drop)));
        }
        self.sent = sent.then_some((stage, proof));
        self.end_pass();
        Ok(())
    }

    /// Publishes the sent stage again over a new read, which names it by now: the retry rewrites the record's own value,
    /// and its success settles the set.
    fn settle(&mut self) -> Result<(), String> {
        let (stage, proof) = self.sent.as_mut().ok_or("no sent stage")?;
        let held = read(&mut self.client);
        if self.fault == Fault::SettledUnsent {
            let write = self.possible.submit(Some(stage.slot()));
            let named = held.value().checkpoint;
            self.possible.succeeded(write, named, held.version());
            return Ok(());
        }
        let tenure = (self.own, held.value().checkpoint);
        let proof = (&*proof, self.storage.capture_epoch());
        let (client, possible) = (&mut self.client, &mut self.possible);
        let settled = publish(client, possible, &held, tenure, proof, stage);
        answered(settled).map(drop)
    }

    /// Runs `settle`, whose success settles the set. That success has to come from a write of the record's own value:
    /// behind it the store holds the same bytes under another version.
    fn rewritten(
        &mut self,
        settle: impl FnOnce(&mut Self) -> Result<(), String>,
    ) -> Result<(), String> {
        let item = |store: &Shared| store.0.borrow().current(&Key::Shard(shard())).cloned();
        let ahead = item(&self.store).unwrap();
        settle(self)?;
        let behind = item(&self.store).unwrap();
        if behind.version == ahead.version || behind.value != ahead.value {
            return Err("a success with no write of the record's own value".into());
        }
        Ok(())
    }

    /// Ends the suffix step with an own write of the chain, whose end is the one that the trace names in `ev`.
    fn step_end(&mut self, ev: &str) -> Result<&'static str, String> {
        self.terms.take().ok_or("no step is out")?;
        let (own, durable) = (self.own, self.log(|log| log.durable()));
        let write = |client: &mut _, possible: &mut _, held: &Read<ShardRecord>| {
            certify(client, possible, (held, own), durable)
        };
        let ended = if ev == "stepRefused" {
            self.unsent(write)
        } else {
            let held = read(&mut self.client);
            if ev == "stepUnknown" {
                self.store.schedule(Arm::Timeout { commit: true });
            }
            write(&mut self.client, &mut self.possible, &held)
        };
        self.record = stored(&self.store).1;
        match ended {
            Ok(_) => Ok("stepAcknowledged"),
            Err(WriteRefused::Store(StoreError::Namespace)) => Ok("stepRefused"),
            Err(WriteRefused::Store(StoreError::Unknown)) => Ok("stepUnknown"),
            Err(refused) => Err(format!("{refused:?}")),
        }
    }

    /// The loss of the owner and its standby's takeover: the successor has a client, a storage and a set of its own, and
    /// its unopened log stands at the end of every recorded suffix.
    fn take_over(&mut self) -> Result<(), String> {
        let standby = if self.own.owner == own().owner {
            SPARE
        } else {
            OWNER
        };
        let standby = Host::new(standby).unwrap();
        let held = read(&mut self.client);
        let named = self.client.designate(&held, self.own, standby);
        let named = answered(named)?;
        self.client = client(&self.store);
        let taken = self.client.take_over(&named, self.own, standby);
        let taken = answered(taken)?;
        let read = taken.committed();
        let record = read.value();
        let session = session_of(record.generation.get() as u32, 2 * record.attempts);
        let set = PossiblyNamed::new((shard(), session), replay_layout(), record.checkpoint);
        self.possible = set.drained(true);
        self.own = Target::of(record);
        self.storage = storage(session);
        self.log(|log| log.place(suffix_start(record)));
        self.left(read);
        (self.stage, self.proof, self.sent, self.terms) = (None, None, None, None);
        Ok(())
    }

    /// Takes the recipe's step `entry` to the state whose label is `ev`, and returns the label that the code's answer
    /// gives it.
    fn step<'t>(&mut self, entry: &'t str, ev: &str) -> Result<&'t str, String> {
        let (action, pick) = entry.split_once('(').unwrap_or((entry, "0)"));
        let pick: i64 = pick.strip_suffix(')').unwrap().parse().unwrap();
        match action {
            "recordSuffix" => return self.record_suffix(pick as u64),
            "appendBlock" => return self.append(),
            "reserve" => return self.reserve(pick),
            "stepEnd" => return self.step_end(ev),
            "written" if self.fault == Fault::WrittenDropped => {}
            "written" => {
                let written = self.log(|log| take(log).map(|(lsn, _)| log.written(lsn)));
                written.ok_or("no block")?;
            }
            "extend" if self.fault == Fault::ExtendDropped => {}
            "extend" if self.fault == Fault::ExtendUntold => self.extend_untold(pick as u64)?,
            "extend" => {
                let step = pick as u64 - self.log(|log| log.head());
                self.store_step(step)?;
            }
            "publish" => self.store_step(0)?,
            "writeUnit" => self.write_unit()?,
            "abandonStage" => {
                let stage = self.stage.take().ok_or("no stage")?;
                stage.abandon(&mut self.possible);
                self.end_pass();
                return Ok("abandon");
            }
            "submit" => {
                let capture = self.stage.as_ref().ok_or("no stage")?.named().capture;
                let proof = self.storage.cut_intact(tenure_of(&self.possible), capture);
                self.proof = Some(answered(proof)?);
            }
            "send" => self.publish(true)?,
            "abandonPending" => self.publish(false)?,
            "commit" => {
                let released = self.store.release();
                if !matches!(released[..], [Outcome::Committed(_)]) {
                    return Err(format!("{released:?}"));
                }
            }
            "settle" => self.rewritten(Self::settle)?,
            "settleByWrite" => self.rewritten(|driver| {
                let held = read(&mut driver.client);
                let (client, possible) = (&mut driver.client, &mut driver.possible);
                answered(confirm(client, possible, &held, driver.own)).map(drop)
            })?,
            "stepOut" => self.terms = Some(UnitTerms::from(&self.possible)),
            "stray" => {
                self.possible.stray();
                self.log(SuffixLog::strayed);
                if let Some(copy) = &mut self.terms
                    && self.fault != Fault::CopyUntold
                {
                    copy.stray();
                }
            }
            "takeover" => self.take_over()?,
            _ => return Err("no call".into()),
        }
        Ok(action)
    }

    /// The model's status of slot `slot`, in its words. A slot in its second use stays in the set's quarantine, so the
    /// quarantine comes last; a slot that the set holds reserved and possibly named at once has no word of the model.
    fn status(&self, slot: u32) -> &'static str {
        let set = &self.possible;
        let reserved = set.reserved.is_some_and(|(held, _)| held == slot);
        match (reserved, set.contains(slot)) {
            (true, true) => "reserved and possibly named",
            (true, false) if self.proof.is_some() => "submitted",
            (true, false) => "reserved",
            (false, true) if set.named == Some(slot) => "named",
            (false, true) => "pending",
            (false, false) if set.quarantined.contains(&slot) => "quarantined",
            (false, false) => "free",
        }
    }

    /// Compares the model's state `state` with `label` and with what the code holds, and names the first member that
    /// differs.
    fn agree(&self, label: &str, state: &Value) -> Result<(), &'static str> {
        let own = own_last(&self.record, tenure_of(&self.possible).1);
        let end = suffix_start(&self.record);
        let (version, stored) = stored(&self.store);
        let slot_of = |named: Option<NamedCheckpoint>| named.map_or(-1, |named| named.slot.into());
        let store = self.store.0.borrow();
        let sent = store.parked().iter().filter_map(|(_, write)| match write {
            Write::Exact { expect, value } if *expect == version => ShardRecord::decode(value).ok(),
            _ => None,
        });
        let sent: Vec<i64> = sent.map(|record| slot_of(record.checkpoint)).collect();
        let slots = 0..self.possible.layout().slots;
        let status: Vec<Value> = slots.map(|slot| json!([slot, self.status(slot)])).collect();
        let set = UnitTerms::from(&self.possible);
        let again = self.proof.is_none() && self.terms.unwrap_or(set).quarantined;
        let step = |copy: UnitTerms| copy.reserved.map_or(-1, |(slot, _)| slot.into());
        let step: i64 = self.terms.map_or(-2, step);
        let slots = &state[SLOTS];
        let admitted = json!(slots["reuses"] == true || slots["again"] == false);
        let mut compared = vec![
            ("ev", &state[EV], json!(label)),
            ("own", &state[LOG]["own"], json!(own.is_some())),
            (
                "chain",
                &state[LOG]["chain"],
                json!(self.record.ancestry.as_slice().len()),
            ),
            ("floor", &state[LOG]["floor"], json!(self.floor)),
            (
                "start",
                &state[LOG]["start"],
                json!(own.map_or(end, |own| own.start)),
            ),
            ("reserved", &state[LOG]["reserved"], json!(end)),
            ("status", &state[SLOTS]["status"], json!({ "#map": status })),
            (
                "named",
                &state[SLOTS]["named"],
                json!(slot_of(stored.checkpoint)),
            ),
            (
                "inflight",
                &state[SLOTS]["inflight"],
                json!({ "#set": sent }),
            ),
            (
                "reuses",
                &state[SLOTS]["reuses"],
                json!(self.possible.reuses()),
            ),
            ("step", &state[SLOTS]["step"], json!(step)),
            ("again", &state[SLOTS]["again"], json!(again)),
        ];
        if let Some(copy) = self.terms {
            compared.push((
                "reuses of the copy",
                &state[SLOTS]["reuses"],
                json!(copy.reuses),
            ));
        }
        if let (Some(stage), None) = (&self.stage, &self.proof) {
            compared.push(("admits", &admitted, json!(self.admits(stage))));
        }
        self.log(|log| {
            let origin = log.recorded().start;
            compared.push(("origin", &state[LOG]["origin"], json!(origin)));
            compared.push(("head", &state[LOG]["head"], json!(log.head())));
            compared.push(("durable", &state[LOG]["durable"], json!(log.durable())));
            if log.is_open() {
                let reserved = json!(log.reserved());
                compared.push(("reserved of the log", &state[LOG]["reserved"], reserved));
                compared.push(("capacity", &state[LOG]["capacity"], json!(log.capacity())));
                compared.push((
                    "turns",
                    &state[LOG]["turns"],
                    json!(log.turning().is_some()),
                ));
            }
        });
        let differs = compared.iter().find(|(_, model, code)| *model != code);
        differs.map_or(Ok(()), |(member, ..)| Err(member))
    }
}

/// Replays `json`, whose recipe is `recipe`, under `fault`, and returns the trace's states or names the first state
/// that disagrees and its member. A trace of another model text, step count or recipe is refused ahead of the driver.
fn replay((json, recipe): (&str, &str), fault: Fault) -> Result<Vec<Value>, String> {
    let trace = opened::<i64>(json, MODEL, "saturation")?;
    let steps: Vec<&str> = recipe.split(' ').collect();
    if trace.meta["recipe"] != json!(steps) {
        return Err("fixture recipe".into());
    }
    if trace.states.len() != steps.len() + 1 {
        return Err("fixture length".into());
    }
    PLANT.set(match fault {
        Fault::Planted(plant) => Some(plant),
        _ => None,
    });
    FLOORLESS.set(fault == Fault::FloorIgnored);
    NO_QUEUE.set(fault == Fault::QueueIgnored);
    let mut driver = Driver::new(fault);
    let replayed = trace.states.iter().enumerate().try_for_each(|(at, state)| {
        let label = match at.checked_sub(1) {
            None => Ok("init"),
            Some(step) => driver
                .step(steps[step], state[EV].as_str().unwrap_or_default())
                .map_err(|refused| format!("{}: {refused}", steps[step])),
        };
        label
            .and_then(|label| Ok(driver.agree(label, state)?))
            .map_err(|differs| format!("state {at}: {differs}"))
    });
    PLANT.set(None);
    FLOORLESS.set(false);
    NO_QUEUE.set(false);
    replayed.map(|()| trace.states)
}

/// The committed trace `name` with its recipe.
fn trace(name: &str) -> (&'static str, &'static str) {
    let mut traces = FIXTURES.into_iter().zip(RECIPES);
    let ((_, json), recipe) = traces.find(|((trace, _), _)| *trace == name).unwrap();
    (json, recipe)
}

/// A witness of the model's text by its name, over a state and the records of the state ahead of it.
type Witness = fn(&Value, (&Value, &Value)) -> bool;

type Edit = fn(&mut Value);

fn is(state: &Value, ev: &str) -> bool {
    state[EV] == ev
}

/// Each witness of the model with the trace and the state that reach it.
const WITNESSES: [(&str, &str, usize, Witness); 16] = [
    ("RefusedChain", "log", 36, |s, _| is(s, "refusedChain")),
    ("RefusedQueue", "log", 11, |s, _| is(s, "refusedQueue")),
    ("RefusedReserved", "log", 9, |s, _| is(s, "refusedReserved")),
    ("RefusedSlot", "slots", 27, |s, _| is(s, "refusedSlot")),
    ("ChainCleared", "log", 43, |s, (log, _)| {
        is(s, "publish") && log["chain"] == 2 && n::<i64>(&s[LOG], "chain") < 2
    }),
    ("Wrapped", "log", 24, |s, _| {
        is(s, "append") && n::<i64>(&s[LOG], "head") > 2
    }),
    ("Quarantined", "log", 20, |s, _| {
        let status = s[SLOTS]["status"]["#map"].as_array().unwrap();
        status.iter().any(|slot| slot[1] == "quarantined")
    }),
    ("Settled", "log", 6, |s, _| is(s, "settle")),
    ("TakeoverNamed", "log", 32, |s, _| {
        is(s, "takeover") && s[SLOTS]["named"] != -1
    }),
    ("WriteBesideNamed", "log", 16, |s, _| {
        is(s, "writeUnit") && s[SLOTS]["named"] != -1
    }),
    ("AbandonedPending", "slots", 11, |s, _| {
        is(s, "abandonPending")
    }),
    ("SettledByWrite", "settledByWrite", 5, |s, (_, slots)| {
        is(s, "settleByWrite") && slots["inflight"] != json!({ "#set": [] })
    }),
    ("WriteBesideStep", "slots", 25, |s, (_, slots)| {
        is(s, "stepUnknown") && slots["step"] != -2 && s[SLOTS]["wrote"] == slots["step"]
    }),
    ("SecondLap", "log", 24, |s, _| {
        let past = n::<i64>(&s[LOG], "origin") + 2;
        is(s, "append") && n::<i64>(&s[LOG], "head") > past
    }),
    ("ReservedAgain", "log", 22, |s, _| {
        is(s, "reserve") && s[SLOTS]["again"] == true
    }),
    ("StrayBesideStep", "slots", 24, |s, (_, slots)| {
        is(s, "stray") && slots["step"] != -2 && s[SLOTS]["again"] == true
    }),
];

/// The four traces agree with the code at each state, reach each witness of the model at the state that its row names
/// and take each alternative of the model's `step`.
#[test]
fn committed_saturation_traces_replay() {
    let model = std::str::from_utf8(MODEL).unwrap();
    let mut states = Vec::new();
    for ((name, json), recipe) in FIXTURES.into_iter().zip(RECIPES) {
        let replayed = replay((json, recipe), Fault::None);
        states.push((
            name,
            replayed.unwrap_or_else(|error| panic!("{name}: {error}")),
        ));
    }
    for (witness, name, at, holds) in WITNESSES {
        let (_, states) = states.iter().find(|(trace, _)| *trace == name).unwrap();
        let prior = &states[at][PRIOR]["#tup"];
        assert!(holds(&states[at], (&prior[0], &prior[1])), "{witness}");
    }
    let declared = model
        .lines()
        .filter_map(|line| line.trim_start().strip_prefix("val witness"));
    let declared = declared.map(|line| line.split(' ').next().unwrap());
    assert_eq!(
        BTreeSet::from_iter(declared),
        BTreeSet::from(WITNESSES.map(|(witness, ..)| witness)),
        "the model's witnesses, and those reached"
    );
    let ends = [21, 25, 29].map(|at| states[1].1[at][EV].as_str().unwrap());
    assert_eq!(ends, ["stepRefused", "stepUnknown", "stepAcknowledged"]);
    assert_eq!(replay_trace::step_line(model, STEP), Ok(()));
    let alternatives = alternatives(STEP).expect("each alternative is one action");
    assert_eq!(alternatives, TAKEN.map(|(action, _)| action));
    let steps: Vec<&str> = RECIPES
        .iter()
        .flat_map(|recipe| recipe.split(' '))
        .collect();
    let called = |action| {
        steps
            .iter()
            .filter(move |step| step.split('(').next() == Some(action))
    };
    assert_eq!(
        TAKEN.map(|(action, _)| (action, called(action).count())),
        TAKEN
    );
    let count: usize = states.iter().map(|(_, states)| states.len()).sum();
    assert_eq!((steps.len(), count), (104, 108), "steps and states");
}

/// A driver that leaves one call out and each defect planted in the log, the set or the checkpoint module fail at the
/// first state that shows them. Under `Floorless` the region's bound admits the third suffix, which the model refuses
/// for its chain.
#[test]
fn a_departure_of_the_driver_the_log_or_the_set_fails_at_its_state() {
    for (name, fault, error) in [
        ("log", Fault::WrittenDropped, "state 12: durable"),
        ("log", Fault::ExtendDropped, "state 10: reserved"),
        ("log", Fault::ExtendUntold, "state 10: reserved of the log"),
        ("slots", Fault::FlagsUnasked, "state 24: admits"),
        (
            "log",
            Fault::SettledUnsent,
            "state 6: settle: a success with no write of the record's own value",
        ),
        ("slots", Fault::CopyUntold, "state 24: reuses of the copy"),
        ("log", Fault::FloorIgnored, "state 10: capacity"),
        ("log", Fault::RoomOverSent, "state 52: capacity"),
        ("log", Fault::QueueIgnored, "state 11: ev"),
        (
            "log",
            Fault::Planted(Plant::AbandonUnknown),
            "state 4: status",
        ),
        ("log", Fault::Planted(Plant::Floorless), "state 36: ev"),
    ] {
        assert_eq!(replay(trace(name), fault).unwrap_err(), error, "{fault:?}");
    }
}

/// One edit of one recorded member, for each member that the replay compares, fails its trace at the edited state on that
/// member. The two of `stopped` are what a ring that gives room, and a start that moves, behind a stray would leave.
#[test]
fn an_altered_saturation_trace_fails_at_the_state_and_the_member_it_changes() {
    let freed = json!({ "#map": [[0, "named"], [1, "free"], [2, "free"]] });
    let rows = [
        ("log", 36, EV, "ev", json!("recordSuffix")),
        ("log", 33, LOG, "own", json!(true)),
        ("log", 43, LOG, "chain", json!(1)),
        ("log", 21, LOG, "floor", json!(0)),
        ("log", 31, LOG, "start", json!(1)),
        ("log", 23, LOG, "reserved", json!(2)),
        ("log", 32, LOG, "origin", json!(0)),
        ("log", 24, LOG, "head", json!(2)),
        ("log", 25, LOG, "durable", json!(2)),
        ("log", 44, LOG, "capacity", json!(5)),
        ("stopped", 17, LOG, "capacity", json!(3)),
        ("stopped", 17, LOG, "start", json!(1)),
        ("slots", 24, LOG, "turns", json!(true)),
        ("slots", 11, SLOTS, "status", freed),
        ("log", 19, SLOTS, "named", json!(0)),
        ("slots", 21, SLOTS, "inflight", json!({ "#set": [] })),
        ("slots", 26, SLOTS, "reuses", json!(true)),
        ("slots", 28, SLOTS, "step", json!(-2)),
        ("slots", 19, SLOTS, "again", json!(false)),
    ];
    let recorded = opened::<i64>(trace("log").0, MODEL, "saturation").unwrap();
    let members = [LOG, SLOTS].map(|part| recorded.states[0][part].as_object().unwrap());
    let members = members
        .into_iter()
        .flat_map(|part| part.keys().map(String::as_str));
    let compared: BTreeSet<&str> = members.filter(|member| !LEFT.contains(member)).collect();
    let altered = rows.iter().map(|(.., member, _)| *member);
    let altered: BTreeSet<&str> = altered.filter(|member| *member != "ev").collect();
    assert_eq!(altered, compared, "each compared member has its edit");
    for (name, at, part, member, value) in rows {
        let (json, recipe) = trace(name);
        let json = edited(json, |trace| {
            let state = &mut trace["states"][at][part];
            *(if part == EV {
                state
            } else {
                &mut state[member]
            }) = value;
        });
        let failed = replay((&json, recipe), Fault::None).unwrap_err();
        assert_eq!(failed, format!("state {at}: {member}"), "{name}");
    }
}

/// The sets that the alternatives of [`STEP`] draw their arguments from.
const DRAWN: [&str; 5] = [
    "1.to(J)",
    "0.to(LMAX + J)",
    "LSNS",
    "SLOTS",
    "SLOTS.union(Set(-1))",
];

/// The actions that `step` chooses among, in their order. `step` is one choice, and each alternative is the name of an
/// action or one call, behind one draw of its argument from a set of [`DRAWN`] where it has one. `None` for every other
/// form.
fn alternatives(step: &str) -> Option<Vec<&str>> {
    let opens = "  action step = any {";
    step.strip_prefix(opens)?;
    let (items, close) = replay_trace::items(step, opens.len());
    let named = |item: std::ops::Range<usize>| {
        let item = step[item].trim();
        let Some(draw) = item.strip_prefix("nondet ") else {
            return replay_trace::called(item);
        };
        let (draw, call) = draw.split_once(".oneOf() ")?;
        let (name, set) = draw.split_once(" = ")?;
        let one = !name.is_empty() && name.chars().all(char::is_alphanumeric);
        replay_trace::called(call).filter(|_| one && DRAWN.contains(&set))
    };
    let names = items.into_iter().map(named).collect::<Option<_>>()?;
    (&step[close..] == "}").then_some(names)
}

/// An alternative with no comma behind it counts, and a `step` that holds a second choice, beside the first, inside an
/// alternative or inside the set of its draw, is refused.
#[test]
fn the_alternatives_of_the_saturation_step_are_read_whole() {
    let edited = |from: &str, to: &str| {
        assert_eq!(STEP.matches(from).count(), 1, "premise: {from}");
        STEP.replace(from, to)
    };
    let last = edited("    takeover,\n", "    takeover,\n    graceRelease(0)\n");
    let names = TAKEN.iter().map(|(action, _)| *action);
    let names: Vec<&str> = names.chain(["graceRelease"]).collect();
    assert_eq!(alternatives(&last), Some(names));
    let guard =
        "action step = {\n    nondet ordinary = Set(true, false).oneOf()\n    if (ordinary) any {";
    let arms = edited("action step = any {", guard);
    let arms = format!("{arms} else any {{\n    graceRelease(0),\n  }}\n  }}");
    assert_eq!(alternatives(&arms), None);
    let beside = format!("{STEP} else any {{\n    graceRelease(0),\n  }}");
    assert_eq!(alternatives(&beside), None);
    let reserve = "nondet k = SLOTS.oneOf() reserve(k)";
    let inner = format!("any {{\n      graceRelease(0),\n      {reserve}\n    }}");
    assert_eq!(alternatives(&edited(reserve, &inner)), None);
    let filtered =
        "SLOTS.filter(i => any {slots.step == -2, slots.step == i}).oneOf() writeUnit(k)";
    let filtered = edited("SLOTS.oneOf() writeUnit(k)", filtered);
    assert_eq!(alternatives(&filtered), None);
}

/// A trace of another model text, step count or recipe is refused ahead of the driver, and a model whose `step` holds
/// one more choice is refused, also beside the committed declaration in a comment.
#[test]
fn a_saturation_trace_of_another_model_text_step_count_or_recipe_is_refused() {
    let rows: [(&str, Edit); 3] = [
        ("fixture model digest", |trace| {
            trace["#meta"]["saturation"]["model_sha256"] = "0".repeat(64).into();
        }),
        ("fixture length", |trace| {
            trace["states"].as_array_mut().unwrap().pop();
            trace["#meta"]["saturation"]["steps"] = json!(51);
        }),
        ("fixture recipe", |trace| {
            trace["#meta"]["saturation"]["recipe"][20] = "publish(2)".into();
        }),
    ];
    let (json, recipe) = trace("log");
    for (error, edit) in rows {
        let failed = replay((&edited(json, edit), recipe), Fault::None).unwrap_err();
        assert_eq!(failed, error);
    }
    replay_trace::refuses_a_grown_step(MODEL, STEP);
}

/// Quint makes each recipe's trace again; the committed trace must equal it byte for byte, so the workspace's replay
/// of the committed traces replays the model's.
#[test]
#[ignore = "generated saturation traces; the quint lane runs it with Quint on PATH"]
fn generated_saturation_traces_replay() {
    use crate::bind::fixture::ReplayScratch;

    let made = ReplayScratch::tool("saturation", "saturation_fixtures", &[]);
    let mut actions = 0;
    for ((name, committed), recipe) in FIXTURES.into_iter().zip(RECIPES) {
        let generated = made.trace(name);
        assert!(
            generated == committed,
            "{name}: the committed trace differs from the model's"
        );
        let replayed = replay((&generated, recipe), Fault::None);
        let states = replayed.unwrap_or_else(|error| panic!("{name}: {error}"));
        actions += states.len() - 1;
    }
    println!(
        "core replay: traces={} actions={actions} agreement=all",
        FIXTURES.len()
    );
}
