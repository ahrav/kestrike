//! Replays the committed traces of `passPublication` of `quint/joins.qnt` against one storage: a capture pass from its
//! start to the settlement of its Publish, the host's loss at one of three places of it, and the load behind that loss.
//!
//! Each trace under `join_pass_replay_fixtures` is one directed run, from the initial state to the first state at which its
//! witness holds: five runs, 107 steps together. `witnessLostBeforeCommitPaired` is a second run of
//! `witnessLostBeforeCommit`. It writes both units ahead of either read-back, as the owner's pass can send the write of its
//! next run of units beside the read-back of the run before it. Each other run reads a unit back ahead of the next one's
//! write.
//!
//! The world is the parent module's, with the checkpoint slots of the same layout: three of two units each, on the medium
//! that holds the delta blocks. The tenure publishes through a client of its own over the prefix replay's parking store,
//! beside the one that opened its log.
//!
//! # The driver
//!
//! The parent module's table gives the calls of each step that the two projections share. The capture driver takes the
//! first part of a `complete` at `place`, and the prefix driver makes the Publish.
//!
//! | Joint step | Calls |
//! | --- | --- |
//! | `place` | the pass's side list taken; the set's `reserve_stage` over a `Cut` of the walked entries and that side list, then `StagedCheckpoint::encode` over the same `Cut` |
//! | `writeUnit(u)` | `Storage::hold_capture`, then `Storage::submit_capture_unit` around the copy of unit `u` to the medium, the stage's `wrote` and its `returned` |
//! | `readBack(u)` | the stage's `read_back` over the medium's bytes of unit `u` |
//! | `submit` | `Storage::cut_intact`, then the stage's `take_units`; where an `apply` does not follow, also `checkpoint::publish`, whose write the store parks and answers unknown |
//! | `apply(1)` ahead of the reply | that `checkpoint::publish`, which the store commits and acknowledges |
//! | `apply(1)` of a parked write | the double's application of the write as it was received |
//! | `succeed(1)` | the reply adopted and the pass ended; then the driver hands the settled floor to the log by `SuffixLog::covered` |
//! | `unresolved(1)` | the pass ended; the unknown reply came at the submission |
//! | `lose` | the log's unread blocks read; then the volume, the storage, the client, the set and the stage dropped |
//! | `recover` | the parent's load, over a storage of a second tenure, which installs nothing |
//!
//! After the walk the storage pass stays live. The driver ends it at `succeed` or `unresolved`; if loss comes before
//! `submit`, it drops the storage with the pass still live. On adopting a Publish outcome the owner moves to `Finishing` and
//! attempts to end the pass on a later turn.
//!
//! # What is compared
//!
//! - The capture and the suffix model's variables and `idOf` with `startCut`, as the parent module compares them. From
//!   `place` to the end of the pass its cursor stands one past the last slot, its side list is empty and the model's phase
//!   is `done`, where the parent's pass is over at the `complete`.
//!   The set may hold a second slot, so the prefix comparison takes the parent's of the set.
//! - The stage at the `place`: a reader of the slot decodes it to the entries that the walk gave. The set admits it until
//!   the `submit`. Ahead of the loss and outside the one call that is answered, the set's next free slot is the lowest that
//!   the model's `possible` and `quar` leave, or none while the replay holds the stage.
//! - The prefix model's variables as the prefix replay compares them, where an entry of the model is one entry of the
//!   checkpoint. From the first `writeUnit` to the `submit` the model still has the earlier capture in the placed slot, so
//!   the ghosts below take that slot's comparison. Behind a loss the store's half and the medium's are compared, and the
//!   host's memory stands in the trace as it did ahead of the loss.
//! - `slot`: the stage's. `wrote`: the units of the slot that hold the stage's bytes, where every other one holds what the
//!   medium held at the `place`. `back`: the units that the stage holds as verified; behind the `submit`, and behind a loss
//!   ahead of one, as it held them at the last `readBack`. `pub`: the number of the write that submitted the stage.
//! - The cut of a parked write against `askedCut`, or against `startCut` until the model holds one, and the floor that the
//!   driver handed the log: none until `succeeded` holds the pass's Publish, and the model's cut from there on.
//!
//! No code stands for `late`, which two of the witnesses read. The prefix model's `pending` is compared at no state, as in
//! the prefix replay.
//!
//! # What is not reached
//!
//! No trace has a placement refused, a unit command that fails or lands late, a read-back that differs, a Publish that the
//! store refuses, a record read, a Confirm, or a step between two units. In none does the store commit a Publish whose reply
//! is lost behind the commit, and no host is lost while the Publish's call is under way. The copies take the place of the
//! volume's unit commands, and the owner's own order of these calls is not run.

use super::*;
use crate::replay_trace::opened;
use crate::storage::checkpoint::tests as slots;
use crate::storage::checkpoint::{Checkpoint, PLANT, Plant, StagedCheckpoint};
use crate::storage::device::BlockWrite;
use crate::storage::ledger::EngineBudget;
use crate::storage::prefix_replay_tests::{self as prefix, Apart, Fault, Parking, Staged};
use crate::storage::record::Crc32c;
use crate::storage::recovery::checkpoint::Cut;
use crate::storage::store_tests::{client, shard};

static RUNS: [Run; 5] = runs![
    "join_pass_replay_fixtures";
    "witnessLostBeforeCommit": 19, "2b33ada6ba1020438243f3013321e543c2e7501b8b597137af472b10e959ce04";
    "witnessUnknownPublishRecovered": 22, "1cd9b9c86870a38cbe2a16bb998c51267313dcfafa863ba489519ac845572c6c";
    "witnessLostAfterCommit": 25, "e6e1136154ef549fed6642c6245f598b4a114e0a3408cd05a2b531c72d60f52a";
    "witnessAppliedBehindLoss": 22, "c044262c43c444ae2c31c458d56cae814c3b33f5b1a3f00f786664219d0d1ecb";
    "witnessLostBeforeCommitPaired": 19, "108bae70f2583047caf0f60e5da41c3c3448d694ab3b4917f2773b55661759b8";
];
/// The model files that a trace pins: those of the parent module, then the prefix model.
const MODELS: [(&str, &[u8]); 4] = {
    let [joins, capture, suffix] = super::MODELS;
    let prefix = include_bytes!("../../../../quint/prefix.qnt");
    [joins, capture, suffix, ("prefix_sha256", prefix)]
};
/// The steps of the traces by the action they take.
const TAKEN: [(&str, usize); 16] = [
    ("apply", 3),
    ("bind", 10),
    ("blockDone", 11),
    ("lose", 5),
    ("place", 5),
    ("publish", 10),
    ("readBack", 10),
    ("recover", 5),
    ("remove", 1),
    ("scan", 15),
    ("seal", 11),
    ("start", 5),
    ("submit", 3),
    ("succeed", 1),
    ("unresolved", 2),
    ("writeUnit", 10),
];
/// The variables of the prefix model in a joint state.
const PREFIX: &str = "joinsCase::P::";
/// The units of a checkpoint slot, the projection's `STAGE`.
const STAGE: u32 = 2;

/// How the replay drives the steps: as the table of the module doc says, or with the one departure of a control.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Driver {
    Faithful,
    /// A change that no suffix log recorded releases the pass ahead of its first unit.
    PassReleased,
    /// The stage of the `place` lacks one of the walk's entries.
    EntryDropped,
    /// The set loses the reservation that the `place` made.
    ReservationDropped,
    /// The pass takes another start at the `place`.
    StartMoved,
    /// The pass stands behind the step that adopts what became of its Publish.
    PassKept,
    /// The stage takes `writeUnit(1)` as written, and no byte moves.
    WriteDropped,
    /// `readBack(1)` makes no call.
    ReadBackDropped,
    /// A `readBack` reads the unit that was written last, whichever it names.
    LastReadBack,
    /// An `apply` makes no call, so the store keeps its record.
    ApplyDropped,
}

/// One joint step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    /// A step that the parent module's drivers take.
    Shared(super::Step),
    Place,
    WriteUnit(u32),
    ReadBack(u32),
    Submit,
    /// What becomes of the pass's Publish: its `apply`, its `succeed` or its `unresolved`.
    Settle(prefix::Step),
}

impl Step {
    /// The step that a recipe entry names. The projection has no `complete`, and its first own write is the pass's Publish.
    /// A `certify` and an `extend` write the record through the log's client, which the prefix driver does not count.
    fn parse(entry: &str) -> Option<Self> {
        Some(match entry {
            "place" => Self::Place,
            "writeUnit(0)" => Self::WriteUnit(0),
            "writeUnit(1)" => Self::WriteUnit(1),
            "readBack(0)" => Self::ReadBack(0),
            "readBack(1)" => Self::ReadBack(1),
            "submit" => Self::Submit,
            "apply(1)" => Self::Settle(prefix::Step::Apply(1)),
            "succeed(1)" => Self::Settle(prefix::Step::Succeed(1)),
            "unresolved(1)" => Self::Settle(prefix::Step::Unresolved(1)),
            "complete" | "certify" | "extend" => return None,
            _ => Self::Shared(super::Step::parse(entry)?),
        })
    }

    /// The step as the parent module's comparison takes it.
    fn shared(self) -> Option<super::Step> {
        match self {
            Self::Shared(step) => Some(step),
            Self::Place => Some(super::Step::Capture(capture::Step::Complete)),
            _ => None,
        }
    }
}

/// One joint state, with the prefix model's variables that its driver reads.
struct State<'t> {
    shared: super::State<'t>,
    prefix: prefix::State,
}

impl State<'_> {
    /// The event that the suffix model's half of the joint action `act` records behind this state, where `waits` tells
    /// whether the driver's call of its Publish is still to be made.
    fn event<'e>(&'e self, act: &'e str, waits: bool) -> &'e str {
        let ahead = &*self.shared.suffix.ev;
        match act {
            "place" | "writeUnit" | "readBack" | "submit" | "succeed" => ahead,
            "unresolved" => "sendPass",
            "apply" if waits => "publishPass",
            "apply" => "landAsked",
            act => event(act, ahead),
        }
    }
}

/// What the pass staged, which the replay keeps from the placement on, behind the stage and behind the loss.
struct Made {
    staged: Staged,
    /// The bytes of the slot at the placement, and the capture that they stand for.
    ahead: (Vec<u8>, i64),
}

/// The checkpoint half of a run: the store that parks a write, the tenure's client over it, the prefix driver, and what
/// stands for the projection's ghosts.
struct Publishing {
    driver: Driver,
    store: Parking,
    client: Client<Parking, MemLog>,
    prefix: prefix::Driver,
    /// The stage, from its placement to its Publish.
    stage: Option<StagedCheckpoint>,
    made: Option<Made>,
    /// The units that the stage held as verified when a comparison last read it.
    verified: BTreeSet<u32>,
    /// The number of the write that submitted the stage, 0 ahead of it.
    submitted: i64,
    lost: bool,
}

impl Host {
    /// Runs `f` over the parts of the world that a Publish goes through, with `client`, which reaches the store by `store`.
    fn slots<T>(
        &mut self,
        (store, client): (&mut Parking, &mut Client<Parking, MemLog>),
        f: impl FnOnce(&mut prefix::World<'_>) -> T,
    ) -> T {
        let prefix = self.prefix();
        f(&mut prefix::World {
            store,
            client,
            possible: &mut self.possible,
            image: &mut self.media.borrow_mut()[..prefix],
            own: self.own,
        })
    }

    /// The bytes of slot `slot` in `medium`, the bytes of a medium from its first.
    fn slot<'m>(&self, medium: &'m [u8], slot: u32) -> &'m [u8] {
        let first = self.possible.layout().prefix_unit(slot, 0);
        let first = first.expect("a slot of the layout") as usize;
        &medium[first * IO_UNIT..][..STAGE as usize * IO_UNIT]
    }
}

impl Publishing {
    /// The checkpoint half of the tenure that `host` serves, whose record names the empty checkpoint of the start.
    fn over(host: &mut Host, driver: Driver) -> Self {
        let mut store = Parking::over(host.store.clone(), Fault::None);
        let mut client = store.client();
        let first = host.first;
        let image = suffix::empty_image(host.possible.layout(), first);
        let units = &host.slot(&image, first.slot)[..first.units as usize * IO_UNIT];
        let first = vec![Staged::empty(first, units.to_vec())];
        let prefix = host.slots((&mut store, &mut client), |world| {
            prefix::Driver::over(world, first, Fault::None)
        });
        Self {
            driver,
            store,
            client,
            prefix,
            stage: None,
            made: None,
            verified: BTreeSet::new(),
            submitted: 0,
            lost: false,
        }
    }

    /// Runs `step`, which the trace's step `following` follows and which takes the joint state `before` to `after`.
    fn act(
        &mut self,
        (host, tenure): (&mut Host, &mut Tenure<'_, '_>),
        (step, following): (Step, Option<Step>),
        (before, after): (&State<'_>, &State<'_>),
    ) -> Result<(), String> {
        let storage = tenure.storage;
        let last = self.written(host)?.last().copied();
        let through = (&mut self.store, &mut self.client);
        match step {
            Step::Shared(step) => {
                let states = (&before.shared.suffix, &after.shared.suffix);
                let taken = tenure.act(host, step, states)?;
                return taken.then_some(()).ok_or_else(|| "a refusal".into());
            }
            Step::Place => {
                let (capture, [walked, saved]) = tenure.capture.complete_walk()?;
                let entries = &[walked, saved].concat()[..];
                let checkpoint = Checkpoint {
                    shard: shard(),
                    session: host.session,
                    capture,
                };
                let walked = match self.driver {
                    Driver::EntryDropped => &walked[1..],
                    _ => walked,
                };
                let (mut cut, unlimited) = (Cut::new(), &EngineBudget::unlimited());
                for entry in walked {
                    let pushed = cut.push(entry, unlimited);
                    pushed.map_err(|refused| format!("place {refused:?}"))?;
                }
                cut.save(saved.to_vec().into());
                let reserved = host.possible.reserve_stage(checkpoint, &cut);
                let reserved = reserved.map_err(|refused| format!("place {refused:?}"))?;
                let seal = (Crc32c::detect(), BlockWrite::Atomic);
                let stage =
                    StagedCheckpoint::encode(seal, reserved, (&cut, &mut Vec::new()), unlimited);
                let stage = stage.map_err(|(refused, _)| format!("place {refused:?}"))?;
                let held = host.slots(through, |world| self.prefix.content(world, stage.slot()));
                if stage.units().len() != STAGE as usize {
                    return Err("a stage of another size".into());
                }
                let layout = *host.possible.layout();
                let image = slots::prefix(&layout, stage.slot(), stage.units());
                let limits = capture::limits(storage);
                let decoded = slots::whole_entries(&layout, stage.named(), limits, &image);
                if decoded != Some(canonical(entries.to_vec())) {
                    return Err("place: staged entries".into());
                }
                match self.driver {
                    Driver::ReservationDropped => {
                        let named = Some(host.first);
                        host.possible = PossiblyNamed::new((shard(), host.session), layout, named);
                    }
                    Driver::StartMoved => storage.pool().capture_lock().unwrap().step_at(0),
                    _ => {}
                }
                let ahead = host.slot(&host.media.borrow(), stage.slot()).to_vec();
                self.made = Some(Made {
                    staged: self.prefix.staged(&stage, checkpoint, entries),
                    ahead: (ahead, held),
                });
                self.stage = Some(stage);
            }
            Step::WriteUnit(unit) => {
                let stage = self.stage.as_mut().ok_or("writeUnit of no stage")?;
                let counter = tenure.capture.counter.ok_or("writeUnit of no pass")?;
                let held = storage.hold_capture(counter);
                held.map_err(|error| format!("writeUnit hold {error:?}"))?;
                if self.driver == Driver::PassReleased {
                    assert!(release_capture(storage), "no pass to release");
                }
                let dropped = self.driver == Driver::WriteDropped && unit == 1;
                let mut submitted = false;
                let copied = host.slots(through, |world| {
                    storage.submit_capture_unit(counter, || {
                        submitted = true;
                        match dropped {
                            true => stage.wrote(unit),
                            false => world.write_unit(stage, unit),
                        }
                    })
                });
                if submitted && copied.is_err() {
                    return Err("writeUnit of a refused unit".into());
                }
                copied.map_err(|error| format!("writeUnit {error:?}"))?;
            }
            Step::ReadBack(1) if self.driver == Driver::ReadBackDropped => {}
            Step::ReadBack(unit) => {
                let unit = match self.driver {
                    Driver::LastReadBack => last.ok_or("readBack ahead of a write")?,
                    _ => unit,
                };
                let stage = self.stage.as_mut().ok_or("readBack of no stage")?;
                host.slots(through, |world| world.read_unit(stage, unit));
            }
            Step::Submit => {
                let stage = self.stage.take().zip(self.made.as_ref());
                let (mut stage, made) = stage.ok_or("submit of no stage")?;
                let proof = tenure.capture.proved(tenure.dev.pair())?;
                if Some(proof.cut()) != host.start_cut {
                    return Err("the proof names another cut than the start sealed".into());
                }
                // The owner keeps the unit buffers of a stage that read back whole.
                drop(stage.take_units());
                let stage = (stage, (proof, storage.capture_epoch()));
                let following = match following {
                    Some(Step::Settle(step)) => Some(step),
                    _ => None,
                };
                self.submitted = host.slots(through, |world| {
                    let staged = made.staged.clone();
                    self.prefix.capture(world, (stage, staged), following)
                })?;
            }
            Step::Settle(step) => {
                self.settle(host, step)?;
                let succeeds = matches!(step, prefix::Step::Succeed(_));
                let adopts = succeeds || matches!(step, prefix::Step::Unresolved(_));
                if adopts && self.driver != Driver::PassKept {
                    tenure.capture.finish()?;
                }
                if succeeds {
                    let committed = self.prefix.held();
                    tenure.driven(host, |suffix, world| suffix.settled(world, committed))?;
                }
            }
        }
        Ok(())
    }

    /// Runs `step` of the pass's Publish, which an `apply` takes behind the loss as well.
    fn settle(&mut self, host: &mut Host, step: prefix::Step) -> Result<(), String> {
        let applies = matches!(step, prefix::Step::Apply(_));
        if applies && self.driver == Driver::ApplyDropped {
            return Ok(());
        }
        host.slots((&mut self.store, &mut self.client), |world| {
            self.prefix.step(world, step, None)
        })?;
        if let prefix::Step::Apply(id) = step
            && self.prefix.committed(id)
            && let Some(Made { staged, .. }) = &self.made
        {
            host.published = (staged.named, staged.rows.clone());
        }
        Ok(())
    }

    /// The units of the pass's slot that hold the stage's bytes on the medium.
    fn written(&self, host: &Host) -> Result<BTreeSet<u32>, String> {
        let Some(Made { staged, ahead }) = &self.made else {
            return Ok(BTreeSet::new());
        };
        let media = host.media.borrow();
        let held = host.slot(&media, staged.named.slot);
        let mut written = BTreeSet::new();
        for unit in 0..STAGE {
            let at = unit as usize * IO_UNIT..(unit as usize + 1) * IO_UNIT;
            if held[at.clone()] == staged.units[at.clone()] {
                written.insert(unit);
            } else if held[at.clone()] != ahead.0[at] {
                return Err(format!("pass: bytes of unit {unit}"));
            }
        }
        Ok(written)
    }

    /// Compares the store's record, the checkpoint slots, the projection's own four ghosts of the stage, the parked cut and
    /// the settled floor with the joint state `st`, and names the first that differs.
    fn agree(&mut self, host: &mut Host, st: &State<'_>) -> Result<(), String> {
        let written = self.written(host)?;
        if let Some(stage) = &self.stage {
            if !host.possible.admits(stage) {
                return Err("pass: slot reservation".into());
            }
            let verified = (0..STAGE).filter(|unit| stage.unit_verified(*unit));
            self.verified = verified.collect();
        }
        let made = self.made.as_ref();
        let submitted = self.submitted;
        let apart = Apart {
            staged: (made.filter(|_| submitted == 0 && !written.is_empty()))
                .map(|made| (made.staged.named.slot, made.ahead.1)),
            lost: self.lost,
        };
        let compared = host.slots((&mut self.store, &mut self.client), |world| {
            self.prefix.agree(world, &st.prefix, apart)
        });
        compared.map_err(|variable| format!("prefix: {variable}"))?;
        let slot = made.map_or(-1, |made| i64::from(made.staged.named.slot));
        let ghost = |name: &str| &st.shared.joint[name];
        let members = |name: &str| -> Option<BTreeSet<i64>> {
            let members = ghost(name).as_array()?.iter();
            members.map(Value::as_i64).collect()
        };
        let holds = |name: &str, units: &BTreeSet<u32>| {
            members(name) == Some(units.iter().map(|unit| i64::from(*unit)).collect())
        };
        let asked = ghost(&format!("{SUFFIX}askedCut")).as_u64();
        let cut = asked.or_else(|| ghost("startCut").as_u64());
        let learned = members(&format!("{PREFIX}succeeded"));
        let learned = learned.is_some_and(|learned| learned.contains(&submitted));
        let floor = (submitted > 0 && learned).then_some(st.shared.suffix.cut);
        let uncompared = self.lost || self.prefix.in_call();
        let taken = |slot: &u32| {
            let sets = ["possible", "quar"].map(|name| members(&format!("{PREFIX}{name}")));
            (sets.iter().flatten()).any(|slots| slots.contains(&i64::from(*slot)))
        };
        let free = (0..host.possible.layout().slots).find(|slot| !taken(slot));
        let free = free.filter(|_| self.stage.is_none());
        for (component, agrees) in [
            ("free slot", uncompared || host.possible.free_slot() == free),
            ("slot", *ghost("slot") == slot),
            ("units written", holds("wrote", &written)),
            ("units read back", holds("back", &self.verified)),
            ("submitted Publish", *ghost("pub") == submitted),
            (
                "parked cut",
                self.store.parked_cuts().iter().all(|held| *held == cut),
            ),
            ("settled floor", host.suffix.floor == floor),
        ] {
            if !agrees {
                return Err(format!("pass: {component}"));
            }
        }
        Ok(())
    }

    /// Drops the lost tenure's stage, its two clients and its set. The store is read through clients of no tenure from here
    /// on, and a set that names no slot gives the layout: no fence ran, so no set of a second tenure can be made.
    fn dropped(&mut self, host: &mut Host) {
        (self.stage, self.lost) = (None, true);
        self.client = self.store.client();
        host.client = client(&host.store);
        let (tenure, layout) = ((shard(), host.session), *host.possible.layout());
        host.possible = PossiblyNamed::new(tenure, layout, None);
    }
}

/// Replays `json`, the trace of a witness or an altered copy of it, under `driver`, and returns the action of each step
/// whose state it compared.
///
/// # Errors
///
/// As the parent module's `replay`; `fixture loss` for a recipe that loses no host.
fn replay(json: &str, driver: Driver) -> Result<Vec<String>, String> {
    let trace = pinned(json, &MODELS)?;
    let tagged = opened::<i64>(json, MODELS[0].1, "joins")?.states;
    let at = |i: usize| move |error: String| format!("state {i}: {error}");
    let state = |i: usize| -> Result<State<'_>, String> {
        Ok(State {
            shared: super::State::read(&trace, i)?,
            prefix: prefix::State::read(&tagged[i], PREFIX)?,
        })
    };
    let recipe = trace["#meta"]["joins"]["recipe"].as_array().unwrap();
    let steps = (1..).zip(recipe).map(|(i, entry)| {
        let entry = entry.as_str().unwrap_or_default();
        let step = Step::parse(entry).ok_or_else(|| at(i)("recipe".into()))?;
        Ok((entry.split('(').next().unwrap_or_default(), step))
    });
    let steps = steps.collect::<Result<Vec<_>, String>>()?;
    let loses = |(_, step): &(&str, Step)| *step == Step::Shared(super::Step::Lose);
    let lost = steps.iter().position(loses).ok_or("fixture loss")?;
    let layout = suffix::replay_layout();
    let storage = heap(&layout);
    let limits = capture::limits(&storage);
    let (mut host, session) = Host::seeded(super::Driver::Faithful, limits)?;
    host.suffix.shared = true;
    let mut before = state(0).map_err(at(0))?;
    let mut acts = Vec::new();
    stepped(&before.shared, 0, "init", "init").map_err(at(0))?;
    // The first tenure's storage, volume and drivers end with this block.
    let mut publishing = {
        let (storage, buffers) = (storage, arena_with(4, 9));
        let mut tenure = Tenure::attached(&mut host, &storage, &buffers, session)?;
        let mut publishing = Publishing::over(&mut host, driver);
        (publishing.agree(&mut host, &before)).map_err(at(0))?;
        (tenure.agree(&mut host, &before.shared, None)).map_err(at(0))?;
        for (i, (act, step)) in (1..).zip(&steps[..lost]) {
            let after = state(i).map_err(at(i))?;
            let following = steps.get(i).map(|(_, step)| *step);
            let waits = publishing.prefix.in_call();
            let world = (&mut host, &mut tenure);
            let acted = publishing.act(world, (*step, following), (&before, &after));
            acted.map_err(at(i))?;
            tenure.capture.stands = match step {
                Step::Place => true,
                Step::Settle(prefix::Step::Succeed(_) | prefix::Step::Unresolved(_)) => false,
                _ => tenure.capture.stands,
            };
            stepped(&after.shared, i, act, before.event(act, waits)).map_err(at(i))?;
            publishing.agree(&mut host, &after).map_err(at(i))?;
            let agreed = tenure.agree(&mut host, &after.shared, step.shared());
            agreed.map_err(at(i))?;
            acts.push((*act).to_owned());
            before = after;
        }
        let drained = tenure.drained(&mut host, &before.shared.suffix);
        drained.map_err(at(lost + 1))?;
        publishing
    };
    publishing.dropped(&mut host);
    for (i, (act, step)) in (lost + 1..).zip(&steps[lost..]) {
        let after = state(i).map_err(at(i))?;
        let waits = publishing.prefix.in_call();
        match step {
            Step::Shared(super::Step::Lose | super::Step::Recover) => {}
            Step::Settle(step @ prefix::Step::Apply(_)) => {
                publishing.settle(&mut host, *step).map_err(at(i))?;
            }
            _ => return Err(at(i)("no tenure serves".into())),
        }
        stepped(&after.shared, i, act, before.event(act, waits)).map_err(at(i))?;
        if after.shared.capture != before.shared.capture {
            return Err(at(i)("capture: the lost host's memory".into()));
        }
        let kept = |name: &&str| {
            let name = format!("{PREFIX}{name}");
            tagged[i][&name] == tagged[i - 1][&name]
        };
        if !prefix::HOST.iter().all(kept) {
            return Err(at(i)("prefix: the lost host's memory".into()));
        }
        let recovers = *step == Step::Shared(super::Step::Recover);
        if recovers {
            let model = suffix::state_under(&trace, i, SUFFIX).map_err(at(i))?;
            let loaded = host.recovered(&heap(&layout), limits, &after.shared.suffix, &model);
            publishing.prefix.loaded(loaded.map_err(at(i))?);
            host.ghosts(&after.shared).map_err(at(i))?;
        }
        publishing.agree(&mut host, &after).map_err(at(i))?;
        if !recovers {
            host.lost(&after.shared.suffix).map_err(at(i))?;
            host.ghosts(&after.shared).map_err(at(i))?;
        }
        acts.push((*act).to_owned());
        before = after;
    }
    Ok(acts)
}

/// Whether `witness` holds in joint state `i` of `trace`, by its definition in the projection's module.
fn holds(witness: &str, trace: &Value, i: usize) -> bool {
    let joint = &trace["states"][i];
    let list = |name: &str| joint[name].as_array().unwrap().clone();
    let submitted = joint["pub"].as_i64().filter(|&id| id > 0);
    let pass_named = submitted.is_some() && joint[format!("{PREFIX}namedId")] == joint["pub"];
    let learned = list(&format!("{PREFIX}succeeded")).contains(&joint["pub"]);
    let pending = list(&format!("{PREFIX}pending"));
    let waits = pending.iter().any(|own| own["id"] == joint["pub"]);
    let loads = joint["act"] == "recover" && !list(&format!("{SUFFIX}recovered")).is_empty();
    let late = joint["late"].as_bool().unwrap();
    let stage = Vec::from_iter((0..STAGE).map(Value::from));
    let excluded = list(&format!("{SUFFIX}excludedIds"));
    let saved = joint[CAPTURE]["side"].as_array().unwrap().iter();
    let mut saved = saved.filter_map(|e| joint["idOf"][e["id"].to_string()].as_i64());
    loads
        && match witness {
            "witnessLostBeforeCommit" | "witnessLostBeforeCommitPaired" => {
                list("back") == stage && joint["pub"] == 0
            }
            "witnessUnknownPublishRecovered" => pass_named && !late && !waits && !learned,
            "witnessLostAfterCommit" => {
                pass_named && learned && saved.any(|id| excluded.contains(&id.into()))
            }
            "witnessAppliedBehindLoss" => pass_named && late,
            _ => false,
        }
}

fn run(witness: &str) -> &'static Run {
    let run = RUNS.iter().find(|run| run.witness == witness);
    run.expect("a replayed witness")
}

/// Each committed trace agrees with the storage, its log, its pass, the checkpoint slots, the media and the store's record at
/// its initial state and after each step, 107 together, and the witness of each run holds at the last state of its trace and
/// at no earlier one.
#[test]
fn committed_pass_traces_replay() {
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

/// A driver that departs from the table at one step fails at the state of that step, or at the first that shows it. So does
/// the faithful driver over two
/// planted defects of the code: a set that takes a write of unknown outcome for one that was never sent, and a fold of the
/// suffix that applies no removal. A driver that reads back the unit it wrote last alone fails the one trace that writes
/// both units ahead of a read-back, and passes the others.
#[test]
fn a_departure_of_the_driver_the_set_or_the_fold_fails_at_a_named_state() {
    for (witness, driver, error) in [
        (
            "witnessLostBeforeCommit",
            Driver::EntryDropped,
            "state 13: place: staged entries",
        ),
        (
            "witnessLostBeforeCommit",
            Driver::ReservationDropped,
            "state 13: pass: slot reservation",
        ),
        (
            "witnessLostBeforeCommit",
            Driver::StartMoved,
            "state 13: capture: t0",
        ),
        (
            "witnessUnknownPublishRecovered",
            Driver::PassKept,
            "state 19: capture: cursor",
        ),
        (
            "witnessLostAfterCommit",
            Driver::PassKept,
            "state 23: capture: cursor",
        ),
        (
            "witnessLostBeforeCommit",
            Driver::PassReleased,
            "state 14: writeUnit Released",
        ),
        (
            "witnessLostBeforeCommit",
            Driver::WriteDropped,
            "state 16: pass: units written",
        ),
        (
            "witnessLostBeforeCommit",
            Driver::ReadBackDropped,
            "state 17: pass: units read back",
        ),
        (
            "witnessLostAfterCommit",
            Driver::ApplyDropped,
            "state 22: prefix: named",
        ),
        (
            "witnessAppliedBehindLoss",
            Driver::ApplyDropped,
            "state 21: prefix: named",
        ),
    ] {
        let failed = replay(run(witness).json, driver).unwrap_err();
        assert_eq!(failed, error, "{witness} under {driver:?}");
    }
    for run in &RUNS {
        let last = replay(run.json, Driver::LastReadBack).err();
        let error = match run.witness {
            "witnessLostBeforeCommitPaired" => Some("state 16: pass: units read back"),
            _ => None,
        };
        assert_eq!(last.as_deref(), error, "{}", run.witness);
    }
    PLANT.set(Some(Plant::AbandonUnknown));
    let abandoned = replay(run("witnessUnknownPublishRecovered").json, Driver::Faithful);
    PLANT.set(None);
    assert_eq!(abandoned.unwrap_err(), "state 18: prefix: possible");
    DELTA_REPLAY_PLANT.with(|plant| plant.set(Some(DeltaReplayPlant::NoExclusion)));
    let kept = replay(run("witnessLostAfterCommit").json, Driver::Faithful);
    DELTA_REPLAY_PLANT.with(|plant| plant.set(None));
    assert_eq!(kept.unwrap_err(), "state 25: load: recovered entries");
}

/// Each edit of one recorded variable, made alone, fails its trace at the state it changes, on the component that the
/// variable is compared by: the projection's own four ghosts of the stage, the placed slot's content, which the model keeps
/// to the Publish, the parked cut, what stands behind the loss, and one variable of the two other models for each place
/// where this replay calls their comparison. The parent module's edits hold the rest of those two.
#[test]
fn an_altered_pass_trace_fails_at_the_state_it_changes() {
    let (ahead, unknown, behind, applied) = (
        "witnessLostBeforeCommit",
        "witnessUnknownPublishRecovered",
        "witnessLostAfterCommit",
        "witnessAppliedBehindLoss",
    );
    let content = |placed: i64| {
        let slots = [[0, 0], [1, placed], [2, 0]].map(|pair| pair.map(int));
        serde_json::json!({ "#map": slots })
    };
    let host = "prefix: the lost host's memory";
    let memory = "capture: the lost host's memory";
    let rows: [(&str, usize, &str, Value, &str); 31] = [
        (ahead, 13, "slot", int(2), "pass: slot"),
        (ahead, 13, "wrote", Value::Null, "pass: units written"),
        (ahead, 14, "wrote", set(&[]), "pass: units written"),
        (ahead, 18, "wrote", set(&[0]), "pass: units written"),
        (ahead, 15, "back", set(&[]), "pass: units read back"),
        (behind, 21, "back", set(&[0]), "pass: units read back"),
        (unknown, 18, "pub", int(0), "pass: submitted Publish"),
        (ahead, 14, "P::content", content(1), "prefix: content"),
        (ahead, 18, "P::content", content(1), "prefix: content"),
        (behind, 21, "P::content", content(0), "prefix: content"),
        (unknown, 19, "P::inflight", set(&[]), "prefix: inflight"),
        (behind, 23, "P::possible", set(&[0, 1]), "prefix: possible"),
        (applied, 20, "P::inflight", set(&[]), "prefix: inflight"),
        (applied, 21, "P::ver", int(0), "prefix: ver"),
        (behind, 24, "P::known", int(7), host),
        (behind, 24, "P::knownNamed", int(7), host),
        (behind, 24, "P::knownId", int(7), host),
        (behind, 24, "P::succeeded", set(&[1, 7]), host),
        (behind, 24, "P::possible", set(&[7]), host),
        (behind, 24, "P::quar", set(&[7]), host),
        (behind, 24, "P::reuses", true.into(), host),
        (
            behind,
            25,
            "P::recovered",
            "cold".into(),
            "prefix: recovered",
        ),
        (behind, 22, "S::ev", "landAsked".into(), "suffix: event"),
        (applied, 21, "S::ev", "publishPass".into(), "suffix: event"),
        (unknown, 19, "S::askedCut", int(0), "pass: parked cut"),
        (behind, 22, "S::cut", int(0), "suffix: stored cut"),
        (applied, 21, "S::cut", int(0), "suffix: stored cut"),
        (ahead, 14, "C::st.phase", "idle".into(), "capture: phase"),
        (ahead, 14, "C::st.cursor", int(0), "capture: cursor"),
        (behind, 17, "C::st.side", set(&[]), "capture: side list"),
        (ahead, 18, "C::st.clock", int(9), memory),
    ];
    for (witness, i, variable, value, component) in rows {
        let (variable, field) = match variable.split_once('.') {
            Some((variable, field)) => (variable, Some(field)),
            None => (variable, None),
        };
        let name = match variable.contains("::") {
            true => format!("joinsCase::{variable}"),
            false => variable.to_owned(),
        };
        let edited = altered(run(witness).json, |trace| {
            let held = &mut trace["states"][i][&name];
            let held = match field {
                Some(field) => &mut held[field],
                None => held,
            };
            assert_ne!(*held, value, "the edit changes nothing");
            *held = value;
        });
        let failed = replay(&edited, Driver::Faithful).unwrap_err();
        assert_eq!(
            failed,
            format!("state {i}: {component}"),
            "{witness}: {variable}"
        );
    }
    // A trace that holds the Publish pending again and names the event of a call that waits agrees with itself alone.
    let edited = altered(run(unknown).json, |trace| {
        let pending = format!("{PREFIX}pending");
        trace["states"][19][&pending] = trace["states"][18][&pending].clone();
        trace["states"][20][format!("{SUFFIX}ev")] = "publishPass".into();
    });
    let failed = replay(&edited, Driver::Faithful).unwrap_err();
    assert_eq!(failed, "state 20: suffix: event");
}

/// A trace of another text of any of the four model files, of another count of steps or of another recipe is refused.
#[test]
fn a_pass_trace_of_another_model_text_step_count_or_recipe_is_refused() {
    let refused = |edit: &dyn Fn(&mut Value)| {
        let json = run("witnessUnknownPublishRecovered").json;
        let altered = altered(json, |trace| edit(&mut trace["#meta"]["joins"]));
        replay(&altered, Driver::Faithful).unwrap_err()
    };
    for (member, error) in [
        ("model_sha256", "fixture model digest"),
        ("capture_sha256", "fixture capture_sha256"),
        ("suffix_sha256", "fixture suffix_sha256"),
        ("prefix_sha256", "fixture prefix_sha256"),
    ] {
        let other = digest(b"another text");
        let failed = refused(&|record| record[member] = other.clone().into());
        assert_eq!(failed, error);
    }
    let failed = refused(&|record| record["steps"] = 21.into());
    assert_eq!(failed, "fixture steps");
    for (state, entry, error) in [
        (13, "complete", "state 13: recipe"),
        (13, "certify", "state 13: recipe"),
        (13, "extend", "state 13: recipe"),
        (14, "writeUnit(2)", "state 14: recipe"),
        (20, "apply(2)", "state 20: recipe"),
        (18, "read", "state 18: recipe"),
        (21, "scan", "fixture loss"),
        (22, "submit", "state 22: no tenure serves"),
        (
            19,
            "succeed(1)",
            "state 19: succeed of a write with no acknowledged reply",
        ),
    ] {
        let failed = refused(&|record| record["recipe"][state - 1] = entry.into());
        assert_eq!(failed, error, "{entry}");
    }
}

/// Quint makes each witness's trace again; the committed fixture must equal it byte for byte, so the workspace replay of
/// the committed fixtures replays the models' traces.
#[test]
#[ignore = "generated pass traces; the quint lane runs it with Quint on PATH"]
fn generated_pass_traces_replay() {
    use crate::bind::fixture::ReplayScratch;

    let mode = ["--pass-publication", "--timeout", "0"];
    let traces = ReplayScratch::tool("join", "joins_fixtures", &mode);
    let declared = RUNS.iter().map(|run| run.witness.to_owned()).collect();
    assert_eq!(
        crate::replay_trace::written(traces.path()),
        declared,
        "regenerated trace names differ from the declaration"
    );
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
