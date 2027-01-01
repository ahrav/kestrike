//! Replays two committed runs of the model `suffixClosed` of `quint/suffix.qnt`, each against a fresh storage. In each the
//! storage returns a retired slot under a closed admission, ahead of any durable record of its entry's removal, the host is
//! lost, and the next load gives the entry back with its bytes.
//!
//! Each trace under `closed_replay_fixtures` is one directed run of eight steps, from the initial state to the first state
//! at which its witness holds. In `witnessClosedReleaseRecovered` an eviction ahead of the close records the removal. In
//! `witnessDrainedReleaseRecovered` the close's drain ends the mapping and records none. The world is the parent module's,
//! and so are the calls of each step that the two share.
//!
//! # The driver
//!
//! | Model step | Calls |
//! | --- | --- |
//! | `fill(1, 1, false)` | the parent's `bind(0, 1)`, then its `publish(0)` |
//! | `seal`, `complete` | the parent's `seal` and `blockDone` |
//! | `evict(1)` | the parent's `remove(0)`, taken |
//! | `close` | `Storage::close` |
//! | `drain(1)` | `Storage::close_service` under an allowance of 1 step, of 2 and so on, until a call removes the mapping |
//! | `service(1)` | the parent's `release(0)`: one certification of the slots, then `Storage::service` until the slot returns; behind it one call more |
//! | `lose` | the log's unread blocks read, then the volume dropped with no quiesce |
//! | `recover` | the parent's load, over the storage of a second tenure, which installs nothing |
//!
//! `fill`, `complete`, `service` and `drain` are several calls where the model takes one step. A call of the drain that
//! cannot pay for the removal at most moves the sweep's cursor. The one that pays keeps too small an allowance for a slot
//! service in a later stage of `close_service`: the driver refuses a drain of which any call's report counts a slot-service
//! call. From the drain to the `service` the suffix driver holds the unit by an entry of its own, which no
//! record of the log stands behind.
//!
//! The read at the `lose` seals the open removal of the first run and acknowledges its block to the log in memory, and
//! writes the block to no medium. So no volume is dropped here with a removal still open.
//!
//! # What is compared
//!
//! - While the tenure serves, those variables of the suffix model that the suffix driver compares over a volume, with the
//!   words that wake the volume for the log, and its `live` set against the entry of each resident slot of the storage and
//!   against that of each occupied pair of its index. A slot or a pair of no entry that the driver named fails. The durable
//!   prefix and the certified end stand against the two bounds that a service judges a return by as well: the prefix that
//!   the log published and the end that the volume adopted.
//! - `closed` with `Storage::is_closed`.
//! - `retired` with the retired slots: the entry's unit and id, and the block that the slot's own position word names, or
//!   the model's -1 for the word `NO_RECORD`.
//! - `returned` with what the `service` left: the unit and the id of each slot that it returned at a position which the
//!   log's durable prefix does not cover, and the id of the fill whose record the medium holds on the extent then. While
//!   the tenure serves, the allocator's free runs cover the extent of a returned entry and of no other.
//! - `drained` with each entry whose pair the drain took out of the index.
//! - At the `lose` and the `recover`, what the parent compares there. The load is whole: no damage, nothing withheld and
//!   every entry installable. Behind a loss no storage serves, so `closed` is held to false and `retired` to none, and
//!   `returned` and `drained` stand as the tenure left them.
//! - `claim` and `proof` with their initial values, which no step of the two runs moves and no storage answers.
//!
//! # What is not reached
//!
//! The model's claims, its placements and a capture pass take no step here, so nothing shows a claim behind the close, a
//! pass in flight at the close or at the drain, or the drain's bar on a later capture. No second tenure takes the volume
//! over, and the load installs nothing. The model
//! lets a retired unit return under an open admission once the durable prefix covers its removal. The storage waits for the
//! certified end, and no such return is driven.

use super::*;
use crate::index::{Bucket, Identity, ShardIndex};
use crate::storage::boundary_tests::free_runs;
use crate::storage::recovery::NO_RECORD;
use crate::storage::tables::{SlotIndex, SlotState};
use crate::storage::{AllocationId, WorkBudget};

static RUNS: [Run; 2] = runs![
    "closed_replay_fixtures";
    "witnessClosedReleaseRecovered": 8, "57f9a66a9dcd4b689832e9f4590e71d94715f22aedae0ba5996ad89761eabdf8";
    "witnessDrainedReleaseRecovered": 8, "0cf6f2c256bad24f77b0666b3324c6c64d8500d2d1562a982c51d0181e8a25bc";
];
/// The file that holds the model, whole, as a trace pins it.
const MODEL: &[u8] = MODELS[2].1;
/// The variables of the suffix model that the module imports. The module's own stand in a state under their bare names.
const SUFFIX: &str = "suffixClosed::S::";
/// The model's session of the first tenure, which stands for [`SESSION`].
const FIRST: u64 = 2;
/// The calls of a `service`, on the one slot that the two runs fill.
const RELEASE: super::Step = super::Step::Capture(capture::Step::Release(0));
/// The largest allowance that a drain tries, and that of the service behind a return.
const ALLOWANCE: usize = 1024;

/// How the replay drives the steps: as the table of the module doc says, or with the one departure of a control.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Driver {
    Faithful,
    /// The certification and the service procedure of a `service` run ahead of the `close` too, where no slot may return
    /// and each compared observation stands.
    ServedOpen,
    /// A `close` makes no call, and the replay leaves `closed` uncompared while the tenure serves.
    Unclosed,
    /// The fill of another key writes the returned extent behind the return, ahead of the loss.
    Overwritten,
}

/// One step of a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    /// A step that the parent module's drivers take.
    Shared(super::Step),
    Fill,
    Close,
    Drain,
    Service,
}

impl Step {
    /// The step that a recipe entry names, over the one key and the one unit that the two runs use.
    fn parse(entry: &str) -> Option<Self> {
        use super::Step::{BlockDone, Capture, Lose, Recover, Seal};
        Some(match entry {
            "fill(1, 1, false)" => Self::Fill,
            "seal" => Self::Shared(Seal),
            "complete" => Self::Shared(BlockDone),
            "evict(1)" => Self::Shared(Capture(capture::Step::Remove(0))),
            "close" => Self::Close,
            "drain(1)" => Self::Drain,
            "service(1)" => Self::Service,
            "lose" => Self::Shared(Lose),
            "recover" => Self::Shared(Recover),
            _ => return None,
        })
    }
}

/// The model's `Claim`.
#[derive(Debug, PartialEq, Eq, serde::Deserialize)]
struct Claim {
    kind: String,
    unit: i64,
}

/// The model's `Retired`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Deserialize)]
struct Retired {
    unit: i64,
    id: u64,
    position: i64,
}

/// The model's `Return`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Deserialize)]
struct Return {
    session: u64,
    unit: i64,
    id: u64,
    bytes: i64,
}

/// The model's `Drain`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Deserialize)]
struct Drain {
    session: u64,
    id: u64,
}

/// The module's own variables.
#[derive(serde::Deserialize)]
struct Own {
    closed: bool,
    claim: Claim,
    retired: BTreeSet<Retired>,
    proof: String,
    returned: BTreeSet<Return>,
    drained: BTreeSet<Drain>,
}

/// The suffix model's variables that the suffix driver does not read.
#[derive(serde::Deserialize)]
struct Beside {
    live: Vec<Mutation>,
    turn: usize,
}

/// One state of a trace.
struct State {
    suffix: suffix::State,
    beside: Beside,
    own: Own,
    recovered: Recovered,
}

impl State {
    fn read(trace: &Value, i: usize) -> Result<Self, String> {
        Ok(Self {
            suffix: suffix::state_under(trace, i, SUFFIX)?,
            beside: suffix::state_under(trace, i, SUFFIX)?,
            own: suffix::state_under(trace, i, "")?,
            recovered: suffix::state_under(trace, i, SUFFIX)?,
        })
    }

    /// Whether this is state `i` of `trace`, which the action `name` produced.
    fn follows(&self, trace: &Value, i: usize, name: &str) -> Result<(), String> {
        if self.beside.turn != i {
            return Err("turn".into());
        }
        let taken = &trace["states"][i]["mbt::actionTaken"];
        let named = *taken == name && self.suffix.ev == name;
        named.then_some(()).ok_or_else(|| "event".into())
    }
}

/// An entry that the driver named, as the storage holds it.
struct Held {
    id: u64,
    unit: i64,
    /// The bind turn that its fill's bytes were made from, and the entry of the fill's reservation.
    turn: i64,
    entry: CaptureEntry,
    allocation: AllocationId,
    /// The state of its slot, while the slot's word names the entry's incarnation.
    state: Option<SlotState>,
}

/// The entries that the driver named in this tenure.
fn held(tenure: &Tenure<'_, '_>, host: &Host) -> Vec<Held> {
    let held = host.ids.iter().filter_map(|(&turn, &id)| {
        let (entry, unit) = tenure.capture.entry(turn)?;
        let own = AllocationId::of_record_tag(entry.allocation);
        let slot = tenure.storage.slot_state(SlotIndex(entry.slot()));
        let state = slot.filter(|(_, incarnation)| *incarnation == own.incarnation());
        Some(Held {
            id,
            unit,
            turn,
            entry: entry.clone(),
            allocation: own,
            state: state.map(|(state, _)| state),
        })
    });
    held.collect()
}

/// The retired slots of the storage as the model names them.
fn retired(tenure: &Tenure<'_, '_>, host: &Host) -> Result<BTreeSet<Retired>, String> {
    let held = held(tenure, host);
    let named = |(unit, word): (i64, u64)| {
        let waits = |own: &&Held| own.unit == unit && own.state == Some(SlotState::Retired);
        let own = held
            .iter()
            .find(waits)
            .ok_or("a retired slot of no entry")?;
        let position = match word {
            NO_RECORD => -1,
            word => (word >> LSN_SHIFT) as i64,
        };
        Ok(Retired {
            unit,
            id: own.id,
            position,
        })
    };
    tenure.capture.retired()?.into_iter().map(named).collect()
}

/// The id and the model unit of the entry of each resident slot, which the driver named. Every slot of the storage is read.
fn resident(tenure: &Tenure<'_, '_>, host: &Host) -> Result<BTreeSet<(u64, i64)>, String> {
    let held = held(tenure, host);
    let slots = (0..).map_while(|slot| Some((slot, tenure.storage.slot_state(SlotIndex(slot))?)));
    let resident = slots.filter(|(_, (state, _))| *state == SlotState::Resident);
    let named = |(slot, (_, incarnation))| {
        let holds = |own: &&Held| {
            (own.allocation.slot().0, own.allocation.incarnation()) == (slot, incarnation)
        };
        let own = held.iter().find(holds);
        let own = own.ok_or("suffix: a resident slot of no entry")?;
        Ok((own.id, own.unit))
    };
    resident.map(named).collect()
}

/// The id and the model unit of the entry that each occupied pair of the index names, which the driver named. Every shard is
/// read under its gate. A closed admission refuses a lookup, and this read asks none.
fn mapped(tenure: &Tenure<'_, '_>, host: &Host) -> Result<BTreeSet<(u64, i64)>, String> {
    let index = tenure.storage.index().expect("a live storage's index");
    let mut pairs: Vec<Identity> = Vec::new();
    for shard in 0..index.geometry.shards().len() {
        let image = index.image.shard(ShardIndex(shard)).expect("a shard");
        // SAFETY: `index` returned, so the storage is live and its index mapping is owned and initialized; the shared
        // borrow of the storage keeps it so.
        let (gate, tables) = unsafe { (image.gate(&index.mapping), image.tables(&index.mapping)) };
        let gate = gate.try_lock().expect("a free shard gate");
        pairs.extend(tables.buckets.iter().flat_map(Bucket::identities));
        gate.release();
    }
    let held = held(tenure, host);
    let named = |pair: Identity| {
        let holds = |own: &&Held| pair == Identity::new(pair.tag, own.allocation);
        let own = held.iter().find(holds);
        let own = own.ok_or("suffix: an index pair of no entry")?;
        Ok((own.id, own.unit))
    };
    pairs.into_iter().map(named).collect()
}

/// The id of the fill whose record the medium holds on the extent of model unit `unit`; 0, which names no fill, where it
/// holds the record of none.
fn stored(tenure: &Tenure<'_, '_>, host: &Host, unit: i64) -> i64 {
    let media = host.media.borrow();
    let held = held(tenure, host).into_iter().find(|own| {
        let at = device_byte(
            tenure.storage,
            ExtentLocator::from_bits(own.entry.extents[0]),
        );
        own.unit == unit
            && capture::recorded(
                tenure.storage,
                (&own.entry, own.turn),
                host.session,
                &media[at..],
            )
    });
    held.map_or(0, |own| own.id as i64)
}

/// Writes the record of another key's fill over the extent of the one entry that `host` names. The record is that of a
/// fill of slot 1 in a world of its own, whose allocator gives the same extent first.
fn overwritten(host: &Host) -> Result<(), String> {
    let storage = heap(&suffix::replay_layout());
    let limits = capture::limits(&storage);
    let (mut other, session) = Host::seeded(super::Driver::Faithful, limits)?;
    let buffers = arena_with(4, 9);
    let mut tenure = Tenure::attached(&mut other, &storage, &buffers, session)?;
    let bind = capture::Step::Bind { slot: 1, unit: 1 };
    tenure.capture.act_attached(&mut tenure.dev, bind)?;
    let (entry, _) = tenure.capture.entry(1).expect("the bound entry");
    let own = host.suffix.entry(1).expect("the entry of the run");
    assert_eq!(entry.extents, own.extents, "the fill took another extent");
    let at = device_byte(&storage, ExtentLocator::from_bits(entry.extents[0]));
    let record = at..at + IO_UNIT;
    let mut media = host.media.borrow_mut();
    let other = other.media.borrow();
    assert_ne!(media[record.clone()], other[record.clone()]);
    media[record.clone()].copy_from_slice(&other[record]);
    Ok(())
}

/// The driver of the module's own steps, with what stands for the model's two ghosts of them.
struct Closing {
    driver: Driver,
    returned: BTreeSet<Return>,
    drained: BTreeSet<Drain>,
}

impl Closing {
    /// Runs `step`, which takes the model's state `before` to `after`.
    fn act(
        &mut self,
        (host, tenure): (&mut Host, &mut Tenure<'_, '_>),
        step: Step,
        (before, after): (&State, &State),
    ) -> Result<(), String> {
        let (storage, states) = (tenure.storage, (&before.suffix, &after.suffix));
        match step {
            Step::Shared(step) => {
                let taken = tenure.act(host, step, states)?;
                taken.then_some(()).ok_or_else(|| "a refusal".into())
            }
            Step::Fill => {
                let bind = capture::Step::Bind { slot: 0, unit: 1 };
                for step in [bind, capture::Step::Publish(0)] {
                    tenure.act(host, super::Step::Capture(step), states)?;
                }
                Ok(())
            }
            Step::Close => {
                if self.driver == Driver::ServedOpen {
                    let kept = tenure.act(host, RELEASE, states);
                    if kept != Err("release returned no slot".into()) {
                        return Err(format!("service ahead of the close: {kept:?}"));
                    }
                    self.agree((host, tenure), before)?;
                }
                if self.driver != Driver::Unclosed {
                    storage.close();
                }
                Ok(())
            }
            Step::Drain => self.drain((host, tenure)),
            Step::Service => self.service((host, tenure), (before, after)),
        }
    }

    /// Ends the one mapping of the storage by the close's own sweep, in calls of which no report counts a slot service. Each
    /// entry whose slot leaves the resident ones leaves the index too.
    fn drain(&mut self, (host, tenure): (&mut Host, &Tenure<'_, '_>)) -> Result<(), String> {
        let before = (mapped(tenure, host)?, resident(tenure, host)?);
        let mut removals = (1..=ALLOWANCE).map(|steps| {
            let swept = tenure.storage.close_service(&mut WorkBudget::new(steps));
            let swept = swept.map_err(|error| format!("drain {error:?}"))?;
            let apart = swept.service_calls == 0;
            apart
                .then_some(swept.removed)
                .ok_or_else(|| "the drain counts a slot-service call".to_owned())
        });
        let removed = removals.find(|removed| *removed != Ok(0));
        if removed.ok_or("drain of no mapping")?? != 1 {
            return Err("the drain removed a second mapping".into());
        }
        let drained = &before.0 - &mapped(tenure, host)?;
        if drained != &before.1 - &resident(tenure, host)? {
            return Err("the drain left the index pair of a retired slot".into());
        }
        for (id, unit) in drained {
            host.suffix.unrecorded(id, unit as u64);
            self.drained.insert(Drain { session: FIRST, id });
        }
        Ok(())
    }

    /// Returns the retired slot, and keeps what the medium held on its extent then where no durable record names the removal.
    /// The storage is compared at the return, ahead of one service call more, which reports nothing returned.
    fn service(
        &mut self,
        (host, tenure): (&mut Host, &mut Tenure<'_, '_>),
        (before, after): (&State, &State),
    ) -> Result<(), String> {
        let waited = retired(tenure, host)?;
        let durable = tenure.observed(host, |_, world| world.log().durable());
        tenure.act(host, RELEASE, (&before.suffix, &after.suffix))?;
        for Retired { unit, id, position } in &waited - &retired(tenure, host)? {
            host.suffix.freed(unit as u64);
            if !(0..durable as i64).contains(&position) {
                self.returned.insert(Return {
                    session: FIRST,
                    unit,
                    id,
                    bytes: stored(tenure, host, unit),
                });
            }
        }
        self.agree((host, tenure), after)?;
        let more = tenure.storage.service(&mut WorkBudget::new(ALLOWANCE));
        let more = more.map_err(|error| format!("service {error:?}"))?;
        let none = (more.serviced, more.partial, more.reclaimed_bytes) == (0, 0, 0);
        none.then_some(()).ok_or_else(|| "a second return".into())
    }

    /// Compares the storage, its log, the media and the store's record with the model's state `st`, and names the first
    /// component that differs.
    fn agree(
        &self,
        (host, tenure): (&mut Host, &Tenure<'_, '_>),
        st: &State,
    ) -> Result<(), String> {
        tenure.woken(host)?;
        let agreed = tenure.observed(host, |suffix, world| suffix.agree(world, &st.suffix));
        agreed.map_err(|error| format!("suffix: {error}"))?;
        let words = tenure.storage.pool().journal_words();
        let bounds = [&words.prefix, &tenure.storage.returns.certain];
        let bounds = bounds.map(|bound| bound.load(Ordering::Acquire));
        if bounds != [st.suffix.durable, st.suffix.certified] {
            return Err("suffix: the bounds of a return".into());
        }
        let live = st.beside.live.iter().map(|m| (m.id, m.unit as i64));
        let live: BTreeSet<(u64, i64)> = live.collect();
        if resident(tenure, host)? != live {
            return Err("suffix: live set".into());
        }
        if mapped(tenure, host)? != live {
            return Err("suffix: live set of the index".into());
        }
        let free = free_runs(tenure.storage);
        for own in held(tenure, host) {
            let extent = ExtentLocator::from_bits(own.entry.extents[0]);
            let (start, len) = (extent.start_unit(), u64::from(extent.len_units()));
            let freed = (free.iter()).any(|(at, run)| *at <= start && start + len <= at + run);
            if freed != self.returned.iter().any(|returned| returned.id == own.id) {
                return Err("returned: free runs".into());
            }
        }
        let compared = self.driver != Driver::Unclosed;
        let closed = compared.then(|| tenure.storage.is_closed());
        self.stands((closed, retired(tenure, host)?), &st.own)
    }

    /// Compares the module's own six variables in the state `st` with `closed` and `retired`, which a serving storage gives,
    /// with the two ghosts and with the initial values of the two that no step moves. A `closed` of `None` is not compared.
    fn stands(
        &self,
        (closed, retired): (Option<bool>, BTreeSet<Retired>),
        st: &Own,
    ) -> Result<(), String> {
        let unclaimed = (&*st.claim.kind, st.claim.unit) == ("none", 0);
        for (variable, agrees) in [
            ("closed", closed.is_none_or(|closed| st.closed == closed)),
            ("retired", st.retired == retired),
            ("returned", st.returned == self.returned),
            ("drained", st.drained == self.drained),
            ("claim", unclaimed),
            ("proof", st.proof == "open"),
        ] {
            if !agrees {
                return Err(variable.into());
            }
        }
        Ok(())
    }
}

/// Replays `json`, the trace of a witness or an altered copy of it, under `driver`, and returns the action of each step.
///
/// # Errors
///
/// `fixture` and what is refused, for a trace whose text, record or model does not stand; else the first disagreement,
/// behind the index of its state.
fn replay(json: &str, driver: Driver) -> Result<Vec<String>, String> {
    let trace = parsed(json, "suffix", MODEL)?;
    let at = |i: usize| move |error: String| format!("state {i}: {error}");
    let recipe = trace["#meta"]["suffix"]["recipe"].as_array().unwrap();
    let steps = (1..).zip(recipe).map(|(i, entry)| {
        let entry = entry.as_str().unwrap_or_default();
        let step = Step::parse(entry).ok_or_else(|| at(i)("recipe".into()))?;
        Ok((entry.split('(').next().unwrap_or_default(), step))
    });
    let steps = steps.collect::<Result<Vec<_>, String>>()?;
    let storage = heap(&suffix::replay_layout());
    let limits = capture::limits(&storage);
    let (mut host, session) = Host::seeded(super::Driver::Faithful, limits)?;
    let buffers = arena_with(4, 9);
    let mut tenure = Some(Tenure::attached(&mut host, &storage, &buffers, session)?);
    let mut closing = Closing {
        driver,
        returned: BTreeSet::new(),
        drained: BTreeSet::new(),
    };
    let mut before = State::read(&trace, 0).map_err(at(0))?;
    before.follows(&trace, 0, "init").map_err(at(0))?;
    let serving = tenure.as_ref().expect("the tenure attached above");
    closing
        .agree((&mut host, serving), &before)
        .map_err(at(0))?;
    let mut taken = Vec::new();
    for (i, (name, step)) in (1..).zip(steps) {
        let after = State::read(&trace, i).map_err(at(i))?;
        let acted = match (step, &mut tenure) {
            (Step::Shared(super::Step::Lose), serving @ Some(_)) => {
                let lost = serving.take().expect("a serving tenure");
                if driver == Driver::Overwritten {
                    overwritten(&host)?;
                }
                lost.drained(&mut host, &before.suffix)
            }
            (Step::Shared(super::Step::Recover), None) => Ok(()),
            (_, None) => Err("no tenure serves".into()),
            (_, Some(tenure)) => closing.act((&mut host, tenure), step, (&before, &after)),
        };
        acted.map_err(at(i))?;
        after.follows(&trace, i, name).map_err(at(i))?;
        let agreed = match (&tenure, step) {
            (Some(tenure), _) => closing.agree((&mut host, tenure), &after),
            (None, Step::Shared(super::Step::Recover)) => {
                let successor = heap(&suffix::replay_layout());
                let loaded = host.recovered(&successor, limits, &after.suffix, &after.recovered);
                loaded.and_then(|whole| whole.then_some(()).ok_or("load: not whole".into()))
            }
            (None, _) => host.lost(&after.suffix),
        };
        agreed.map_err(at(i))?;
        if tenure.is_none() {
            let stands = closing.stands((Some(false), BTreeSet::new()), &after.own);
            stands.map_err(at(i))?;
        }
        taken.push(name.to_owned());
        before = after;
    }
    Ok(taken)
}

/// Whether `witness` holds in the state `st`, by its definition in the model.
fn holds(witness: &str, st: &State) -> bool {
    let logged = witness == "witnessClosedReleaseRecovered";
    let drained = |p: &Return| {
        let Return { session, id, .. } = *p;
        st.own.drained.contains(&Drain { session, id })
    };
    let loaded = |p: &Return| {
        let recovered = &mut st.recovered.recovered.iter();
        recovered.any(|r| (r.unit as i64, r.id) == (p.unit, p.id))
    };
    let mut returned = st.own.returned.iter();
    st.suffix.ev == "recover" && returned.any(|p| drained(p) != logged && loaded(p))
}

const LOGGED: &str = "witnessClosedReleaseRecovered";
const DRAINED: &str = "witnessDrainedReleaseRecovered";

fn run(witness: &str) -> &'static Run {
    let run = RUNS.iter().find(|run| run.witness == witness);
    run.expect("a replayed witness")
}

/// Each committed trace agrees with the storage, its log, the media and the store's record at its initial state and after
/// each step, 16 together, and its witness holds at its last state and at no earlier one.
#[test]
fn committed_closed_traces_replay() {
    for run in &RUNS {
        let replayed = replay(run.json, Driver::Faithful);
        let acts = replayed.unwrap_or_else(|error| panic!("{}: {error}", run.witness));
        assert_eq!(acts.len(), run.steps, "{}", run.witness);
        let trace = parsed(run.json, "suffix", MODEL).unwrap();
        let recipe = trace["#meta"]["suffix"]["recipe"].to_string();
        assert_eq!(digest(recipe.as_bytes()), run.recipe, "{}", run.witness);
        let first = (0..=run.steps).find(|&i| holds(run.witness, &State::read(&trace, i).unwrap()));
        assert_eq!(first, Some(run.steps), "{}", run.witness);
    }
}

/// In the first run the close is what lets the slot return. The same certification and the same service procedure, ahead
/// of the close, return no slot and leave each compared observation as it stands, and a driver that leaves the close out
/// gets no slot from them at the `service` itself. In the second run the close is what lets the drain run.
#[test]
fn a_retired_slot_returns_behind_the_close_alone() {
    let served = replay(run(LOGGED).json, Driver::ServedOpen);
    assert_eq!(served.map(|acts| acts.len()), Ok(8));
    for (witness, failure) in [
        (LOGGED, "state 6: release returned no slot"),
        (DRAINED, "state 5: drain Open"),
    ] {
        let unclosed = replay(run(witness).json, Driver::Unclosed).unwrap_err();
        assert_eq!(unclosed, failure, "{witness} with the close left out");
    }
}

/// The load gives the entry, and the record reader reads its bytes on the returned extent: another key's record there,
/// written behind the return, fails that read.
#[test]
fn another_record_on_the_returned_extent_fails_at_the_load() {
    for run in &RUNS {
        let failed = replay(run.json, Driver::Overwritten).unwrap_err();
        assert_eq!(failed, "state 8: load: record bytes", "{}", run.witness);
    }
}

/// Each edit of one recorded variable, made alone, fails its trace at the state it changes, on the component that the
/// variable is compared by: each of the module's own six while the tenure serves, each but `claim` and `proof` behind the
/// loss as well, and one variable of the suffix model for each place where this replay calls its comparison.
#[test]
fn an_altered_closed_trace_fails_at_the_state_it_changes() {
    let none = || set(&[]);
    let waits = |position: i64| {
        serde_json::json!({ "#set": [
            { "unit": int(1), "id": int(1), "position": int(position) },
        ] })
    };
    let returned = |bytes: i64| {
        serde_json::json!({ "#set": [
            { "session": int(2), "unit": int(1), "id": int(1), "bytes": int(bytes) },
        ] })
    };
    let sampled = serde_json::json!({ "kind": "sampled", "unit": int(0) });
    for (witness, i, variable, value, component) in [
        (LOGGED, 5, "closed", false.into(), "closed"),
        (LOGGED, 7, "closed", true.into(), "closed"),
        (LOGGED, 4, "retired", waits(0), "retired"),
        (DRAINED, 5, "retired", waits(1), "retired"),
        (LOGGED, 7, "retired", waits(1), "retired"),
        (LOGGED, 6, "returned", none(), "returned"),
        (DRAINED, 6, "returned", returned(-1), "returned"),
        (DRAINED, 8, "returned", none(), "returned"),
        (DRAINED, 5, "drained", none(), "drained"),
        (DRAINED, 8, "drained", none(), "drained"),
        (LOGGED, 3, "claim", sampled, "claim"),
        (LOGGED, 3, "proof", "taken".into(), "proof"),
        (LOGGED, 1, "S::live", none(), "suffix: live set"),
        (LOGGED, 6, "S::held", set(&[1]), "suffix: held units"),
        (DRAINED, 5, "S::held", none(), "suffix: held units"),
        (LOGGED, 7, "S::phase", "serving".into(), "suffix: phase"),
        (LOGGED, 8, "S::recovered", none(), "load: recovered entries"),
        (LOGGED, 2, "S::turn", int(3), "turn"),
        (LOGGED, 5, "S::ev", "service".into(), "event"),
    ] {
        let edited = altered(run(witness).json, |trace| {
            let held = &mut trace["states"][i][variable.replace("S::", SUFFIX)];
            assert_ne!(*held, value, "the edit changes nothing");
            *held = value;
        });
        let failed = replay(&edited, Driver::Faithful).unwrap_err();
        let wanted = format!("state {i}: {component}");
        assert_eq!(failed, wanted, "{witness}: {variable}");
    }
}

/// A trace of another text of the model file, of another count of steps or of another recipe is refused.
#[test]
fn a_closed_trace_of_another_model_text_step_count_or_recipe_is_refused() {
    let refused = |edit: &dyn Fn(&mut Value)| {
        let altered = altered(run(LOGGED).json, |trace| {
            edit(&mut trace["#meta"]["suffix"]);
        });
        replay(&altered, Driver::Faithful).unwrap_err()
    };
    // The digest of the file's first module alone, which the suffix replay's traces pin.
    let first = digest(suffix::first_module());
    let failed = refused(&|record| record["model_sha256"] = first.clone().into());
    assert_eq!(failed, "fixture model digest");
    let failed = refused(&|record| record["steps"] = 7.into());
    assert_eq!(failed, "fixture steps");
    for entry in [
        "fill(1, 2, false)",
        "evict(2)",
        "service(2)",
        "learn",
        "close()",
        "",
    ] {
        let failed = refused(&|record| record["recipe"][4] = entry.into());
        assert_eq!(failed, "state 5: recipe", "{entry}");
    }
    let failed = refused(&|record| record["recipe"][4] = "drain(1)".into());
    assert_eq!(failed, "state 5: drain Open");
}

/// Quint makes each witness's trace again; the committed fixture must equal it byte for byte, so the workspace replay of
/// the committed fixtures replays the model's traces.
#[test]
#[ignore = "generated closed traces; the quint lane runs it with Quint on PATH"]
fn generated_closed_traces_replay() {
    let tool = ("suffix", "suffix_closed_fixtures", &["--timeout", "0"][..]);
    regenerated(&RUNS, tool, |json| replay(json, Driver::Faithful));
}
