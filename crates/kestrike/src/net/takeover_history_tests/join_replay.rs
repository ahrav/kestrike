//! Replays the committed traces of one projection of the joins, `coveragePreserve` of `quint/joins.qnt`, against the
//! takeover histories' world, driven through the coverage model's and the preservation model's drivers together.
//!
//! Each trace under `join_replay_fixtures` is one directed run, from the initial state to the first state at which its
//! witness holds: four runs, 72 steps together. The world is the preservation replay's: a first tenure over fresh media,
//! and its successor's takeover over the store and the media that tenure left. The coverage driver works on the same
//! store. Model key `k` is an object whose key falls on coverage page `k`.
//!
//! # The driver
//!
//! | Joint step | Calls |
//! | --- | --- |
//! | `init` | the first tenure's cold attach and its fence of both pages |
//! | `fill(k)` ahead of the loss | the tenure's coverage asked whether it admits the fill, then the preservation driver's `fill` |
//! | `capture`, `publish`, `settle` | the preservation driver's `capture`, `applyId` and `ackId` |
//! | `invalidate(k)` | the cover's begin, which returns the page request |
//! | `apply(i)`, recorded as `commit` where the page then covers the entry | the request's run |
//! | `reply(i)`, recorded as `ack` where the tenure acknowledges | the cover's end, then `Storage::invalidate` and slot service |
//! | `timeout(i)` | the cover's end of a lost reply |
//! | `lose` | the first tenure dropped; its client stays for a write that was sent ahead of the loss |
//! | `takeover` up to the last `reply` of a page fence | one `Takeover::run`, with the first tenure's late write inside it |
//! | `recover` | the successor's warm attach, its bootstrap and activation, and a client's GET of each key |
//! | `fill(k)` behind the `recover`, recorded as `refusedFill` | the storage's reservation, then `Owner::receive_fill` |
//!
//! The store double hands each state inside the takeover's call to the comparison: behind each page's read and behind
//! each page's write. The two replies come with the writes, so those states are compared behind the call.
//!
//! Each driver compares its own model's variables, as its module doc says. This module compares `turn` and `act`.
//!
//! # Where the code and the model differ
//!
//! - At the `ack`, `Storage::invalidate` appends a REMOVE where the model appends no record. The log's position is then
//!   one past the model's, that record alone waits for its block, and the retired slot holds the entry's unit, which the
//!   model has among its quarantined ones. [`JOURNALED`] names the two states.
//! - At the `timeout` of `witnessLostReplyExcluded`, the model marks the page for a re-read, where the client answers
//!   that the cover is unresolved. The coverage replay names the state.
//! - At the `recover` of the three witnesses whose load leaves an entry out, the model frees that entry's unit, where the
//!   storage holds it with no slot over it. The owner refuses every fill meanwhile. Once `Owner::replaced` is called, the
//!   unit is free and the whole state agrees.
//! - At the `refusedFill`, the storage refuses a fill of either key ahead of that call, and behind it the covered key's
//!   alone.
//!
//! The duties call `Owner::replaced` behind a Publish that committed, or behind a read that settles an unknown one. The
//! traces hold no such Publish, and the driver makes the call. So the replay shows what the call does and nothing on
//! when it is right.
//!
//! # What is not reached
//!
//! The code leaves an entry out by the fenced pages and by the journal's removal records, the model of these joins by
//! the pages alone. The first tenure is lost ahead of its REMOVE's block, so the traces show the exclusion by the page
//! only. The model admits the page fences ahead of the `fence` and in either order, and the traces take the code's: the
//! preempt, both reads, then both writes. No owner serves the first tenure. No trace takes a `fallback`, a second
//! successor or a second INVALIDATE.

macro_rules! unit_test {
    ($($test:tt)*) => { $crate::library_unit_test! { $($test)* } };
}

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;
use sha2::{Digest, Sha256};

use super::preserve_replay::{self, Joined, Names, State, Step, int};
use super::{BODY, METADATA, Serving, World, content, first};
use crate::failover::records::{CoveragePage, Namespace, Record, ShardRecord};
use crate::net::ownership::session_of;
use crate::replay_trace::{self, Trace};
use crate::storage::owner_fixture::reserve_at;
use crate::storage::store::{Item, Key, Outcome, Store, Unavailable, Write};
use crate::storage::store_tests::stored;
use crate::storage::volume_fixture::arena_with;
use crate::storage::warm_sim::{
    CoverageNames, CoverageReplay, CoverageStep, object_key, predecessor_session,
    storage as tenure_storage,
};
use crate::storage::{CacheVersion, ReceiveError, WorkBudget};

/// One witness of the projection: its committed trace, the steps the trace records and the SHA-256 of its recipe, the
/// compact JSON text of the array under `#meta`.
struct Run {
    witness: &'static str,
    json: &'static str,
    steps: usize,
    recipe: &'static str,
}

macro_rules! runs {
    ($($witness:literal: $steps:literal, $recipe:literal;)*) => {
        [$(Run {
            witness: $witness,
            json: include_str!(concat!("join_replay_fixtures/", $witness, ".itf.json")),
            steps: $steps,
            recipe: $recipe,
        }),*]
    };
}

static RUNS: [Run; 4] = runs![
    "witnessAckedExcludedRetained": 18, "88060feeffab7a5932708005e18af227ac50e96cff26e7c1cdc57afed0aa2716";
    "witnessSuccessorRefusesAcked": 19, "3384afdcf6a16bdabfb423dd4855c17d5587617d0b91caf7c275bfa95fc5e575";
    "witnessFailedCasRetained": 17, "5912783f51d964c6cf5274ddcfb62dc8b110002e21673d47e84ae494c32e45a7";
    "witnessLostReplyExcluded": 18, "4d43b5583a0b11b232abdb8d0ac4c9baa019522b7a4dd2f942b557d85e2ecb74";
];
/// The model files that a trace pins: the member of its record that holds the SHA-256 of the whole file, and the file.
const MODELS: [(&str, &[u8]); 3] = [
    (
        "model_sha256",
        include_bytes!("../../../../../quint/joins.qnt"),
    ),
    (
        "coverage_sha256",
        include_bytes!("../../../../../quint/coverage.qnt"),
    ),
    (
        "preserve_sha256",
        include_bytes!("../../../../../quint/preserve.qnt"),
    ),
];
/// The variables of the coverage model in a joint state.
const COVERAGE: &str = "joinsCase::C::";
/// The object of the preservation model's key `k`, whose key falls on coverage page `k`.
const OBJECT: fn(i64) -> u8 = |k| k as u8 + 2;
const PRESERVE: Names = Names {
    st: "joinsCase::P::st",
    ev: "joinsCase::P::ev",
    object: OBJECT,
    version: CacheVersion(1),
    paged: true,
};
/// The states at which the storage holds the REMOVE of an acknowledged INVALIDATE beside the model, which writes none.
const JOURNALED: [(&str, usize); 2] = [
    ("witnessAckedExcludedRetained", 8),
    ("witnessSuccessorRefusesAcked", 8),
];

/// How the replay drives the joint steps: as the module doc's table says, or with the one departure of a control.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Driver {
    Faithful,
    /// The storage invalidates the entry at the `commit` of its coverage write, ahead of the reply.
    RemovedAtCommit,
    /// The storage makes no call at the `ack`.
    RemovalDropped,
    /// The invalidated entry's unit comes back at the `ack`: its REMOVE is durable and below the volume's certified end.
    UnitReturned,
    /// The store takes the first tenure's late coverage write over the successor's fence.
    StaleTaken,
    /// The takeover reads each page with no entry, so the recovery stands under a fencing that knows no cover. The
    /// coverage half ends at the fencing, which it refuses.
    CoverUnread,
}

/// The takeover's store. Where it `forgets`, a page reads with no entry and is written with those it held.
struct Reading<S> {
    store: S,
    forgets: bool,
    held: BTreeMap<Key, Vec<u8>>,
}

impl<S: Store> Store for Reading<S> {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        let mut item = self.store.read(key)?;
        if self.forgets
            && let (Key::Page(..), Some(item)) = (key, &mut item)
        {
            let mut page = CoveragePage::decode(&item.value).expect("a coverage page");
            self.held.insert(*key, std::mem::take(&mut page.entries));
            item.value = page.encode();
        }
        Ok(item)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        let (Some(entries), Write::Exact { expect, value }) = (self.held.get(key), write) else {
            return self.store.write(key, write);
        };
        let mut page = CoveragePage::decode(value).expect("a coverage page");
        page.entries.clone_from(entries);
        let (expect, value) = (*expect, page.encode());
        self.store.write(key, &Write::Exact { expect, value })
    }

    fn namespace(&self) -> Namespace {
        self.store.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.store.request_us()
    }
}

/// The halves of the joint step of recipe entry `entry`, by tenure `t`.
fn halves(entry: &str, t: i64) -> Option<(CoverageStep, Step)> {
    let (action, rest) = entry.split_once('(').unwrap_or((entry, ")"));
    let argument = rest.strip_suffix(')')?;
    let number = || argument.parse::<i64>().ok();
    let key = || number().filter(|k| (0..2).contains(k));
    let own = |step| Some((CoverageStep::Keep, step));
    match action {
        "fill" => {
            let k = key()?;
            Some((CoverageStep::Fill { t, k: k + 1, v: 1 }, Step::Fill(k)))
        }
        "invalidate" => {
            let k = key()? + 1;
            Some((CoverageStep::Invalidate { t, k, v: 1 }, Step::Keep))
        }
        "apply" => Some((CoverageStep::Apply(number()?), Step::Keep)),
        "reply" => Some((CoverageStep::Reply(number()?), Step::Keep)),
        "timeout" => Some((CoverageStep::Timeout(number()?), Step::Keep)),
        "pageFence" => {
            let p = key()? as u16;
            Some((CoverageStep::Fence { t: 2, p }, Step::Keep))
        }
        _ if !argument.is_empty() => None,
        "capture" => own(Step::Capture),
        // The Publish of each is the one that waits.
        "publish" => own(Step::Apply(0)),
        "settle" => own(Step::Ack(0)),
        "lose" => own(Step::Lose),
        "takeover" => own(Step::Takeover),
        "fence" => own(Step::Fence),
        "recover" => own(Step::Recover),
        _ => None,
    }
}

/// The lowercase hexadecimal SHA-256 of `bytes`.
fn digest(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Replays `json`, the trace of `witness` or an altered copy of it, and returns the action of each step.
///
/// # Errors
///
/// `fixture` and what is refused, for a trace whose text, record or models do not stand; else the first disagreement,
/// behind the index of its state.
fn replay(witness: &str, json: &str, driver: Driver) -> Result<Vec<String>, String> {
    let (_, joins) = MODELS[0];
    let Trace { states, meta } = replay_trace::opened::<i64>(json, joins, "joins")?;
    for (member, model) in &MODELS[1..] {
        if meta[*member] != digest(model) {
            return Err(format!("fixture {member}"));
        }
    }
    let at = |i: usize| move |error: String| format!("state {i}: {error}");
    let recipe = meta["recipe"].as_array().ok_or("fixture recipe")?;
    if states.len() != recipe.len() + 1 {
        return Err("fixture recipe".into());
    }
    let mut steps = Vec::new();
    let mut t = 1;
    for (i, entry) in (1..).zip(recipe) {
        let entry = entry.as_str().unwrap_or_default();
        let (coverage, own) = halves(entry, t).ok_or_else(|| at(i)("recipe".into()))?;
        if own == Step::Lose {
            t = 2;
        }
        steps.push((entry, coverage, own));
    }
    let models = states.iter().enumerate();
    let models = models.map(|(i, state)| State::read(state, &PRESERVE).map_err(at(i)));
    let models: Vec<State> = models.collect::<Result<_, _>>()?;

    let (storage, buffers) = (tenure_storage(1), arena_with(4, 9));
    let half = match driver {
        Driver::UnitReturned => preserve_replay::Driver::InvalidatedReturned,
        _ => preserve_replay::Driver::Faithful,
    };
    let mut preserve = Joined::new(&storage, &buffers, (half, PRESERVE));
    let first = predecessor_session();
    let record: ShardRecord = stored(preserve.records()).1;
    let generation = record.generation.get() as u32;
    let names = CoverageNames {
        fences: [
            0,
            first.get(),
            session_of(generation, (record.attempts + 1) * 2),
        ],
        object: |k| object_key(OBJECT(k - 1)),
    };
    let own = steps
        .iter()
        .map(|(entry, coverage, _)| ((*entry).to_owned(), *coverage));
    let trace = (witness, &states[..], COVERAGE);
    let store = (preserve.records(), &record);
    let mut coverage = CoverageReplay::joined(trace, own.collect(), store, &first, names)?;
    if driver == Driver::StaleTaken {
        coverage.takes_stale();
    }
    preserve.agree(&models[0]).map_err(at(0))?;
    stepped(&states[0], 0, "init").map_err(at(0))?;

    let mut taken = Vec::new();
    let mut target = None;
    let mut i = 1;
    while let Some(&(entry, half, own)) = steps.get(i - 1) {
        let name = entry.split('(').next().unwrap_or_default();
        let (before, after) = (&models[i - 1], &models[i]);
        let ruled = JOURNALED.contains(&(witness, i));
        if let CoverageStep::Invalidate { k, .. } = half {
            target = Some(k);
        }
        let act = match own {
            Step::Takeover => {
                coverage.advance()?;
                let forgets = driver == Driver::CoverUnread;
                let (ended, within) = coverage.within(|store| {
                    let held = BTreeMap::new();
                    let store = Reading {
                        store,
                        forgets,
                        held,
                    };
                    preserve.take_over(after, |_| store)
                });
                // A disagreement inside the call comes ahead of what the call then returned.
                coverage = within?;
                ended.map_err(at(i))?;
                let fenced = coverage.fenced(preserve.fencing().map_err(at(i))?);
                if !forgets {
                    fenced?;
                }
                // The preservation model stands still from its `fence` on, so one comparison behind the call holds for
                // each state inside it.
                let last = coverage.reached();
                for j in i + 2..=last {
                    let st = |j: usize| &states[j][PRESERVE.st];
                    if st(j) != st(i + 1) {
                        return Err(at(j)("a step of the preservation model".into()));
                    }
                }
                preserve.agree(&models[last]).map_err(at(last))?;
                for (j, (entry, ..)) in (i..).zip(&steps[i - 1..last]) {
                    let name = entry.split('(').next().unwrap_or_default();
                    stepped(&states[j], j, name).map_err(at(j))?;
                    taken.push(name.to_owned());
                }
                i = last + 1;
                continue;
            }
            Step::Recover => {
                let mut refused = None;
                let behind = |serving: &mut Serving<'_>| {
                    coverage.advance()?;
                    let Some(&(_, CoverageStep::Fill { k, .. }, _)) = steps.get(i) else {
                        return Ok(());
                    };
                    let resident = serving.resident();
                    let admitted = !revoked(serving, OBJECT(k - 1)).map_err(at(i + 1))?;
                    refused = Some(!admitted);
                    let kept = resident == serving.resident();
                    kept.then_some(())
                        .ok_or_else(|| at(i + 1)("resident slots".into()))?;
                    coverage.answered(admitted)?;
                    // No page covers this key, so its fill shows that the refusal above is the coverage's. Its
                    // publication would wait for the tenure's suffix log, which no step here opens.
                    match revoked(serving, OBJECT(k + 1)).map_err(at(i + 1))? {
                        false => Ok(()),
                        true => Err(at(i + 1)("the fill of an uncovered key is refused".into())),
                    }
                };
                preserve.recover(after, behind).map_err(at(i))??;
                if refused == Some(true) {
                    stepped(&states[i], i, name).map_err(at(i))?;
                    taken.push(name.to_owned());
                    i += 1;
                    "refusedFill".to_owned()
                } else {
                    name.to_owned()
                }
            }
            Step::Lose => {
                coverage.lose()?;
                preserve.take(own, (before, after), ruled).map_err(at(i))?;
                name.to_owned()
            }
            _ => {
                let stood = target.is_some_and(|k| coverage.stands(k));
                let acknowledged = coverage.acknowledged();
                coverage.advance()?;
                let stands = target.is_some_and(|k| coverage.stands(k));
                let (name, own) = match target {
                    Some(k) if stands && !stood => ("commit", Step::Cover(k - 1)),
                    Some(k) if coverage.acknowledged() > acknowledged => {
                        ("ack", Step::Invalidate(k - 1))
                    }
                    _ => (name, own),
                };
                let own = match (driver, own) {
                    (Driver::RemovedAtCommit, Step::Cover(k)) => Step::Invalidate(k),
                    (Driver::RemovalDropped, Step::Invalidate(_)) => Step::Keep,
                    _ => own,
                };
                preserve.take(own, (before, after), ruled).map_err(at(i))?;
                name.to_owned()
            }
        };
        stepped(&states[i], i, &act).map_err(at(i))?;
        taken.push(act);
        i += 1;
    }
    coverage.ended().ok_or("a step is left")?;
    Ok(taken)
}

fn stepped(st: &Value, turn: usize, act: &str) -> Result<(), String> {
    match (st["turn"] == turn, st["act"] == act) {
        (true, true) => Ok(()),
        (false, _) => Err("turn".into()),
        _ => Err(format!("the world took {act}")),
    }
}

/// Whether the serving tenure refuses the bytes of a fill of object `n` as revoked, behind a reservation that it
/// admits. The fill ends here either way.
fn revoked(serving: &mut Serving<'_>, n: u8) -> Result<bool, String> {
    let (metadata, body) = (METADATA as usize, BODY as usize);
    let fill = reserve_at(
        serving.storage,
        &object_key(n),
        PRESERVE.version,
        metadata,
        body,
    );
    let mut fill = fill.map_err(|error| format!("reservation {error:?}"))?;
    let mut budget = WorkBudget::with_io(0, usize::MAX, usize::MAX);
    let received = (serving.owner).receive_fill(&mut fill, &content(n, first(n)), &mut budget);
    fill.abort();
    match received {
        Ok(0) => Err("a fill that takes no byte".into()),
        Ok(_) => Ok(false),
        Err(ReceiveError::Revoked) => Ok(true),
        Err(error) => Err(format!("fill {error:?}")),
    }
}

/// A decided request of the coverage model's `results`.
#[derive(serde::Deserialize)]
struct Decided {
    kind: String,
    ok: bool,
    p: i64,
}

/// A tenure's coverage in the coverage model's `cov`.
#[derive(serde::Deserialize)]
struct Coverage {
    entries: BTreeSet<(i64, i64)>,
    sat: BTreeSet<i64>,
}

/// Whether `witness` holds in the joint state `state`, by its definition in the projection's module.
fn holds(witness: &str, state: &Value) -> bool {
    fn read<T: serde::de::DeserializeOwned>(state: &Value, name: &str) -> T {
        itf::from_value(state[format!("{COVERAGE}{name}")].clone()).unwrap()
    }
    let st = State::read(state, &PRESERVE).unwrap();
    let results: BTreeMap<i64, Decided> = read(state, "results");
    let mut covers = results
        .iter()
        .filter(|(_, decided)| decided.kind == "cover");
    let recovers = state["act"] == "recover";
    let loads = |k: i64| st.recovered.iter().any(|w| st.key(*w) == k);
    match witness {
        "witnessAckedExcludedRetained" => {
            let named = st.entries();
            recovers && !st.recovered.is_empty() && !st.acked.is_disjoint(&named)
        }
        "witnessSuccessorRefusesAcked" => {
            let refused: BTreeSet<(i64, i64, i64)> = read(state, "refused");
            let acks = state[format!("{COVERAGE}acks")]["#set"].as_array().unwrap();
            let refuses = |ack: &Value| {
                let n = |member: &str| ack[member].as_i64().unwrap();
                n("t") == 1 && refused.contains(&(2, n("k"), n("v")))
            };
            let serves = st.phase == "serving" && state[PRESERVE.st]["srv"] == 2;
            state["act"] == "refusedFill" && serves && acks.iter().any(refuses)
        }
        "witnessFailedCasRetained" => {
            recovers && covers.any(|(_, decided)| !decided.ok && loads(decided.p))
        }
        "witnessLostReplyExcluded" => {
            let timed_out: BTreeSet<i64> = read(state, "timedOut");
            let cov: BTreeMap<i64, Coverage> = read(state, "cov");
            let fenced = &cov[&st.ten];
            let covered =
                |k: i64| fenced.entries.contains(&(k + 1, 1)) || fenced.sat.contains(&(k % 2));
            let named = st.entries();
            let left = |w: &i64| {
                let kept = st.acked.contains(w) || st.recovered.contains(w);
                !kept && covered(st.key(*w))
            };
            let excludes = |k: i64| named.iter().any(|w| st.key(*w) == k && left(w));
            let lost = |(i, decided): (&i64, &Decided)| {
                timed_out.contains(i) && decided.ok && excludes(decided.p)
            };
            recovers && covers.any(lost) && loads(1)
        }
        _ => false,
    }
}

fn run(witness: &str) -> &'static Run {
    let run = RUNS.iter().find(|run| run.witness == witness);
    run.expect("a replayed witness")
}

/// The steps of the four traces by their action.
const TAKEN: [(&str, usize); 16] = [
    ("ack", 2),
    ("apply", 9),
    ("capture", 4),
    ("commit", 3),
    ("fence", 4),
    ("fill", 8),
    ("invalidate", 4),
    ("lose", 4),
    ("pageFence", 8),
    ("publish", 4),
    ("recover", 4),
    ("refusedFill", 1),
    ("reply", 8),
    ("settle", 4),
    ("takeover", 4),
    ("timeout", 1),
];

/// Each committed trace agrees with the world at its initial state and after each step, 72 together, but for the values
/// that the module doc names, and its witness holds at its last state and at no earlier one.
#[test]
fn committed_join_traces_replay() {
    let mut counts = BTreeMap::new();
    for run in &RUNS {
        let taken = replay(run.witness, run.json, Driver::Faithful);
        let taken = taken.unwrap_or_else(|error| panic!("{}: {error}", run.witness));
        assert_eq!(taken.len(), run.steps, "{}", run.witness);
        let trace = replay_trace::opened::<i64>(run.json, MODELS[0].1, "joins").unwrap();
        let recipe = digest(trace.meta["recipe"].to_string().as_bytes());
        assert_eq!(recipe, run.recipe, "{}", run.witness);
        let first = trace
            .states
            .iter()
            .position(|state| holds(run.witness, state));
        assert_eq!(first, Some(run.steps), "{}", run.witness);
        for act in taken {
            *counts.entry(act).or_insert(0) += 1;
        }
    }
    let taken: Vec<(&str, usize)> = counts.iter().map(|(act, count)| (&**act, *count)).collect();
    assert_eq!(taken, TAKEN);
    println!(
        "core replay: traces={} actions={} agreement=all",
        RUNS.len(),
        taken.iter().map(|(_, count)| count).sum::<usize>()
    );
}

/// A driver that departs from the table at one step disagrees at the state of that step, and a recovery under a
/// fencing that knows no cover at the `recover`.
#[test]
fn a_driver_that_departs_at_one_step_fails_at_a_named_state() {
    const ACKED: &str = "witnessAckedExcludedRetained";
    let mut failed = Vec::new();
    for (witness, driver, error) in [
        (
            ACKED,
            Driver::RemovedAtCommit,
            "state 7: the REMOVE of an acknowledged INVALIDATE",
        ),
        (
            ACKED,
            Driver::RemovalDropped,
            "state 8: the REMOVE of an acknowledged INVALIDATE",
        ),
        (ACKED, Driver::UnitReturned, "state 8: free payload units"),
        (
            ACKED,
            Driver::CoverUnread,
            "state 18: recovered entries, {0, 1} read",
        ),
        (
            "witnessFailedCasRetained",
            Driver::StaleTaken,
            "state 13: page 0",
        ),
    ] {
        let ended = replay(witness, run(witness).json, driver);
        if ended.as_ref().err().map(String::as_str) != Some(error) {
            failed.push(format!("{driver:?}: {ended:?}"));
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// The variable `name` of either model in a joint state as Quint wrote it.
fn of<'v>(state: &'v mut Value, name: &str) -> &'v mut Value {
    &mut state[format!("joinsCase::{name}")]
}

/// The value of the first entry of the map `map`.
fn first_of(map: &mut Value) -> &mut Value {
    &mut map["#map"][0][1]
}

fn empty() -> Value {
    serde_json::json!({ "#set": [] })
}

/// Each edit of one recorded variable, made alone, fails its trace at the state it changes, on the component that the
/// variable is compared by: each compared variable of either model, the projection's own two, and what stands at the
/// load.
#[test]
fn an_altered_joint_trace_fails_at_the_state_it_changes() {
    type Edit = fn(&mut Value);
    const ACKED: &str = "witnessAckedExcludedRetained";
    const REFUSES: &str = "witnessSuccessorRefusesAcked";
    let rows: &[(&str, usize, &str, Edit)] = &[
        (ACKED, 1, "turn", |st| st["turn"] = int(2)),
        (ACKED, 7, "the world took commit", |st| {
            st["act"] = "apply".into()
        }),
        (ACKED, 7, "page 0", |st| {
            first_of(of(st, "C::pages"))["entries"] = empty()
        }),
        (ACKED, 7, "commits of page 0", |st| {
            first_of(of(st, "C::results"))["ok"] = false.into()
        }),
        (ACKED, 3, "fenced pages of tenure 1", |st| {
            *first_of(of(st, "C::fenced")) = empty()
        }),
        (ACKED, 8, "known pages of tenure 1", |st| {
            first_of(first_of(of(st, "C::known")))["ver"] = int(1);
        }),
        (ACKED, 6, "covered set of tenure 1", |st| {
            first_of(of(st, "C::cov"))["entries"] = empty();
        }),
        (ACKED, 6, "requests in flight", |st| {
            *of(st, "C::inflight") = empty()
        }),
        (ACKED, 7, "requests awaiting a reply", |st| {
            *of(st, "C::pending") = empty()
        }),
        (ACKED, 8, "acknowledgments", |st| {
            *of(st, "C::acks") = empty()
        }),
        (ACKED, 8, "adoptions", |st| {
            *of(st, "C::adoptions") = empty()
        }),
        (ACKED, 8, "count of requests", |st| {
            *of(st, "C::nextId") = int(5)
        }),
        (ACKED, 1, "admitted fill", |st| {
            *of(st, "C::resident") = empty()
        }),
        (ACKED, 1, "withdrawal of tenure 1", |st| {
            of(st, "C::withdrawn")["#set"] = serde_json::json!([int(1)]);
        }),
        (ACKED, 6, "re-reads behind a size rejection", |st| {
            *of(st, "C::oversized") = of(st, "C::inflight").clone();
        }),
        (
            "witnessLostReplyExcluded",
            8,
            "re-reads behind a failed condition",
            |st| {
                *of(st, "C::stale") = empty();
            },
        ),
        (REFUSES, 19, "refused fills", |st| {
            *of(st, "C::refused") = empty()
        }),
        (ACKED, 7, "coverage pages", |st| {
            of(st, "P::st")["covered"] = empty()
        }),
        (ACKED, 8, "coverage pages", |st| {
            of(st, "P::st")["acked"] = empty()
        }),
        (ACKED, 8, "quarantined payload units", |st| {
            of(st, "P::st")["quar"] = empty()
        }),
        (ACKED, 3, "capture event", |st| {
            *of(st, "P::ev") = "captureRefused".into()
        }),
        (ACKED, 18, "recovered entries, {1} read", |st| {
            of(st, "P::st")["recovered"] = empty();
        }),
        (REFUSES, 18, "free row slots", |st| {
            of(st, "P::st")["free"] = empty()
        }),
    ];
    let mut failed = Vec::new();
    for (witness, i, component, edit) in rows {
        let edited =
            replay_trace::edited(run(witness).json, |trace| edit(&mut trace["states"][*i]));
        let ended = replay(witness, &edited, Driver::Faithful);
        let error = format!("state {i}: {component}");
        if ended.as_ref().err() != Some(&error) {
            failed.push(format!("{error} beside {:?}", ended.err()));
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// A trace of another text of any of the three model files, of another count of steps or of another recipe is refused.
#[test]
fn a_joint_trace_of_another_model_text_step_count_or_recipe_is_refused() {
    let run = run("witnessFailedCasRetained");
    let refused = |edit: &dyn Fn(&mut Value)| {
        let altered = replay_trace::edited(run.json, |trace| edit(&mut trace["#meta"]["joins"]));
        replay(run.witness, &altered, Driver::Faithful).unwrap_err()
    };
    for (member, error) in [
        ("model_sha256", "fixture model digest"),
        ("coverage_sha256", "fixture coverage_sha256"),
        ("preserve_sha256", "fixture preserve_sha256"),
    ] {
        let other = "another text";
        assert_eq!(refused(&|record| record[member] = other.into()), error);
    }
    assert_eq!(
        refused(&|record| record["steps"] = 16.into()),
        "fixture length"
    );
    for entry in ["commit", "fill(2)", "apply(x)", "lose(1)", ""] {
        let failed = refused(&|record| record["recipe"][2] = entry.into());
        assert_eq!(failed, "state 3: recipe", "{entry}");
    }
}

/// Quint makes each witness's trace again; the committed fixture must equal it byte for byte, so the workspace replay of
/// the committed fixtures replays the models' traces.
#[test]
#[ignore = "generated join traces; the quint lane runs it with Quint on PATH"]
fn generated_join_traces_replay() {
    use crate::bind::fixture::ReplayScratch;

    let traces = ReplayScratch::tool(
        "join-coverage",
        "joins_fixtures",
        &["--coverage-preserve", "--timeout", "0"],
    );
    let mut steps = 0;
    for run in &RUNS {
        let generated = traces.trace(run.witness);
        assert!(
            generated == run.json,
            "{}: the committed trace differs from the model's",
            run.witness
        );
        let taken = replay(run.witness, &generated, Driver::Faithful);
        let taken = taken.unwrap_or_else(|error| panic!("{}: {error}", run.witness));
        steps += taken.len();
    }
    println!(
        "core replay: traces={} actions={steps} agreement=all",
        RUNS.len()
    );
}
