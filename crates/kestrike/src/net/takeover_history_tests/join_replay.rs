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
//! | `lose` | the first tenure dropped; its client stays, to send the late write that the tenure prepared ahead of the loss |
//! | `takeover` up to the last `reply` of a page fence | one `Takeover::run` behind a vet that admits every record, with the first tenure's late write inside it |
//! | `recover` | the successor's warm attach, its bootstrap and activation, which the fixture calls in the place of a host's bring-up, and a client's GET of each key |
//! | `fill(k)` behind the `recover`, recorded as `refusedFill` | the storage's reservation, then `Owner::receive_fill` |
//!
//! The store double hands each state inside the takeover's call to the coverage half's comparison: behind each page's
//! read, which must find the preempt made, and behind each page's write. The two replies come with the writes, so
//! those states are compared behind the call. Ahead of the first reply a fencing that fenced no page stands for the
//! successor's, and at that reply the returned one's part of the page that the recipe names. No order of adoption is
//! observed. At the `recover` and behind the `refusedFill` the successor's is the one that the serving owner holds. The
//! preservation half is compared with the world ahead of the preempt and once behind the call, and its states up to the
//! last reply are held to the one of the `fence`.
//!
//! Each driver compares its own model's variables, as its module doc says. This module compares `turn` and `act`. At the
//! `refusedFill` the preservation model's state is held to the `recover`'s, and of the storage the fingerprint and the
//! first unit of each resident slot alone to what they were ahead of the fill.
//! `witnessFailedCasRetained` and `witnessLostReplyExcluded` read the failed or timed-out request from the trace, and
//! `witnessSuccessorRefusesAcked` reads `srv`: no comparison holds those values.
//!
//! # Where the code and the model differ
//!
//! Among what is compared:
//!
//! - At the `ack`, `Storage::invalidate` appends a REMOVE where the model appends no record. The log's position is then
//!   one past the model's, that record alone waits for its block, and the retired slot holds the entry's unit, which the
//!   model has among its quarantined ones. [`JOURNALED`] names the two states.
//! - From the `timeout` of `witnessLostReplyExcluded` on, the model marks the page for a re-read, where the client answers
//!   that the cover is unresolved. The coverage replay names the states.
//! - At the `recover` of the three witnesses whose load leaves an entry out, the model frees that entry's unit, where the
//!   storage holds it with no slot over it until `Owner::replaced` is called.
//! - At every `recover` the storage refuses a reservation of either key as `Bootstrapping` until that call. In production
//!   the open of the tenure's suffix log ends this hold, and no step here opens it. Behind the call the storage admits a
//!   reservation, and at the `refusedFill` `Owner::receive_fill` refuses the covered key's bytes.
//!
//! The coverage model's resident set is read at a fill alone. It drops the entry as the INVALIDATE is submitted, where the
//! storage, like the preservation model, holds it until the `ack`.
//!
//! The duties call `Owner::replaced` behind a Publish that committed, or behind a committed Confirm whose record names the
//! checkpoint of a Publish with an unknown outcome. The successor takes neither step in these traces, and the driver makes
//! the call. So the replay shows what the call does and nothing on when it is right.
//!
//! # What is not reached
//!
//! The load leaves an entry out by the fenced pages and by the journal's removal records. The model of these joins
//! leaves it out by its own sets of acknowledged and committed invalidations and asks of the pages that both are
//! fenced. The first tenure is lost ahead of its REMOVE's block, so the load leaves out by the pages alone here. The
//! model admits the page fences ahead of the `fence` and in either order, and the traces take the code's: the
//! preempt, both reads, then both writes. No owner serves the first tenure. No trace takes a `fallback`, a `reread`,
//! a second successor or a second INVALIDATE.
//!
//! Behind its last page write the takeover's fence reads the key one past the record's page count. The model holds
//! the pages of the count and takes no step for that read, so the coverage driver passes over it where the key holds
//! no record or the empty page at its first version. A page count lowered below a page that a tenure wrote is
//! outside the model.

macro_rules! unit_test {
    ($($test:tt)*) => { $crate::library_unit_test! { $($test)* } };
}

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use serde_json::Value;

use super::preserve_replay::{self, Joined, Names, State, Step, int, set};
use super::{BODY, METADATA, Reservation, Serving, content, first};
use crate::failover::evidence::Pair;
use crate::failover::records::{CoveragePage, Namespace, Record, ShardRecord};
use crate::net::ownership::session_of;
use crate::replay_trace::{self, Trace, digest};
use crate::storage::owner_fixture::{CoverageNames, CoverageReplay, CoverageStep, reserve_at};
use crate::storage::page_coverage::page_of;
use crate::storage::store::{Item, Key, Outcome, Store, Unavailable, Write};
use crate::storage::store_tests::{record, stored};
use crate::storage::volume_fixture::arena_with;
use crate::storage::warm_sim::{object_key, storage as tenure_storage};
use crate::storage::{CacheVersion, ReceiveError, WorkBudget, session_at};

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
/// The object of the preservation model's key `k`. Its key falls on coverage page `k % 2`, as the coverage's own
/// [`page_of`] places it on the two pages of the shard: of the objects from 2 up that lie there, it is number `k / 2`,
/// from 0.
const OBJECT: fn(i64) -> u8 = |k| {
    let pages = record().pages;
    let (k, count) = (k as usize, usize::from(pages.get()));
    let on_page = |n: &u8| usize::from(page_of(&object_key(*n), pages)) == k % count;
    let object = (2..=u8::MAX).filter(on_page).nth(k / count);
    object.expect("an object of each page")
};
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
    /// The takeover reads each page with no cover, so the recovery stands under a fencing that knows none. The coverage
    /// half refuses that fencing at its first reply.
    CoverUnread,
    /// The takeover reads page 0 ahead of its first read of the shard's record, and so ahead of its preempt.
    PagesAhead,
    /// `Owner::replaced` is called ahead of the comparison of the load's holds.
    ReplacedEarly,
    /// `Owner::replaced` is not called.
    ReplacedDropped,
    /// The takeover reads the key two past the record's page count behind its read of the key one past it.
    FurtherRead,
    /// The store holds, under the key one past the record's page count, a page that the first tenure fenced.
    PastFenced,
    /// The takeover reads the key one past the record's page count ahead of its first page read.
    EarlyRead,
    /// The takeover reads the key one past the record's page count a second time, behind its first read of it.
    SecondRead,
}

/// The pair that holds the shared reservation.
fn holder(reservation: &RefCell<Reservation>) -> Option<Pair> {
    let reservation = reservation.borrow();
    let holder = reservation.entries.iter().find(|entry| entry.holder);
    holder.map(|entry| entry.pair)
}

/// The takeover's store, which notes a page read `early`, while the reservation still stands with the `holder` ahead of
/// the call. Under [`Driver::CoverUnread`] a page reads with no cover and is written with the one it held.
struct Reading<S> {
    store: S,
    driver: Driver,
    held: BTreeMap<Key, (Vec<u8>, bool)>,
    holder: Option<Pair>,
    reservation: Rc<RefCell<Reservation>>,
    early: Rc<Cell<bool>>,
    /// The page count of the shard record, whose key the fence reads behind its last page write.
    pages: u16,
}

impl<S: Store> Store for Reading<S> {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        if let (Driver::PagesAhead, Key::Shard(shard)) = (self.driver, key) {
            self.read(&Key::Page(*shard, 0))?;
        }
        if matches!(key, Key::Page(..)) && holder(&self.reservation) == self.holder {
            self.early.set(true);
            return Err(Unavailable);
        }
        if let (Driver::EarlyRead, Key::Page(shard, 0)) = (self.driver, key) {
            self.store.read(&Key::Page(*shard, self.pages))?;
        }
        let mut item = self.store.read(key)?;
        if self.driver == Driver::CoverUnread
            && let (Key::Page(..), Some(item)) = (key, &mut item)
        {
            let mut page = CoveragePage::decode(&item.value).expect("a coverage page");
            let cover = (std::mem::take(&mut page.entries), page.saturated);
            self.held.insert(*key, cover);
            page.saturated = false;
            item.value = page.encode();
        }
        if let Key::Page(shard, page) = key
            && *page == self.pages
        {
            match self.driver {
                Driver::FurtherRead => drop(self.store.read(&Key::Page(*shard, page + 1))?),
                Driver::SecondRead => drop(self.store.read(key)?),
                _ => {}
            }
        }
        Ok(item)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        let (Some((entries, saturated)), Write::Exact { expect, value }) =
            (self.held.get(key), write)
        else {
            return self.store.write(key, write);
        };
        let mut page = CoveragePage::decode(value).expect("a coverage page");
        page.entries.clone_from(entries);
        page.saturated = *saturated;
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

/// The action that a recipe entry names.
fn action(entry: &str) -> &str {
    entry.split('(').next().unwrap_or_default()
}

/// Replays `json`, the trace of `run` or an altered copy of it, and returns the action of each step.
///
/// # Errors
///
/// `fixture` and what is refused, for a trace whose text, record or models do not stand or whose recipe is not the run's;
/// else the first disagreement, behind the index of its state.
fn replay(run: &Run, json: &str, driver: Driver) -> Result<Vec<String>, String> {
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
    let own = digest(meta["recipe"].to_string().as_bytes()) == run.recipe;
    if steps.len() != run.steps || !own {
        return Err("fixture recipe of another run".into());
    }
    let models = states.iter().enumerate();
    let models = models.map(|(i, state)| State::read(state, &PRESERVE).map_err(at(i)));
    let models: Vec<State> = models.collect::<Result<_, _>>()?;
    // The preservation model stands still at a step that it does not take.
    let still = |j: usize| match states[j][PRESERVE.st] == states[j - 1][PRESERVE.st] {
        true => Ok(()),
        false => Err(at(j)("a step of the preservation model".into())),
    };

    let (storage, buffers) = (tenure_storage(1), arena_with(4, 9));
    let half = match driver {
        Driver::UnitReturned => preserve_replay::Driver::InvalidatedReturned,
        Driver::ReplacedEarly => preserve_replay::Driver::ReplacedEarly,
        Driver::ReplacedDropped => preserve_replay::Driver::ReplacedDropped,
        _ => preserve_replay::Driver::Faithful,
    };
    let mut preserve = Joined::new(&storage, &buffers, (half, PRESERVE));
    let record: ShardRecord = stored(preserve.records()).1;
    let first = session_at(record.generation.get(), record.attempts - 1);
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
    let trace = (run.witness, &states[..], COVERAGE);
    let store = (preserve.records(), &record);
    let mut coverage = CoverageReplay::joined(trace, own.collect(), store, &first, names)?;
    if driver == Driver::StaleTaken {
        coverage.takes_stale();
    }
    preserve.agree(&models[0]).map_err(at(0))?;
    stepped(&states[0], 0, "init").map_err(at(0))?;

    let mut taken: Vec<String> = Vec::new();
    let mut target = None;
    // The states that the preservation half holds to the one ahead of each, and not to the world.
    let mut still_alone = 0;
    while let Some(&(entry, half, own)) = steps.get(taken.len()) {
        let i = taken.len() + 1;
        let name = action(entry);
        let (before, after) = (&models[i - 1], &models[i]);
        let ruled = JOURNALED.contains(&(run.witness, i));
        if let CoverageStep::Invalidate { k, .. } = half {
            target = Some(k);
        }
        // Each arm drives both halves and gives the action of each step that it took.
        let acts: Vec<String> = match own {
            Step::Takeover => {
                coverage.advance()?;
                if driver == Driver::PastFenced {
                    let past = Key::Page(record.shard, record.pages.get());
                    let fenced = CoveragePage {
                        fence: first.get(),
                        ..CoveragePage::default()
                    };
                    let created = preserve
                        .records()
                        .clone()
                        .write(&past, &Write::Create(fenced.encode()));
                    assert!(matches!(created, Outcome::Committed(_)), "{created:?}");
                }
                let early = Rc::new(Cell::new(false));
                let (ended, within) = coverage.within(|store| {
                    preserve.take_over(after, |world| Reading {
                        store,
                        driver,
                        held: BTreeMap::new(),
                        holder: holder(&world.reservation),
                        reservation: Rc::clone(&world.reservation),
                        early: Rc::clone(&early),
                        pages: record.pages.get(),
                    })
                });
                if early.get() {
                    return Err(at(i + 1)("a page read ahead of the preempt".into()));
                }
                // A disagreement inside the call comes ahead of what the call then returned.
                coverage = within?;
                ended.map_err(at(i))?;
                let fenced = coverage.fenced(preserve.fencing().map_err(at(i))?);
                let last = if driver == Driver::CoverUnread {
                    // The coverage half refuses that fencing at its first reply, state 16 of the control's one trace, and
                    // goes no further.
                    if fenced != Err(at(16)("known pages of tenure 2".into())) {
                        return Err(format!("a fencing that knows no cover: {fenced:?}"));
                    }
                    let mut steps = steps.iter();
                    steps.position(|step| step.2 == Step::Recover).unwrap_or(i)
                } else {
                    fenced?;
                    coverage.reached()
                };
                // The world is compared once behind the call, with the state of the preempt. The preservation model
                // stands still from there on.
                preserve.agree(&models[i + 1]).map_err(at(i + 1))?;
                (i + 2..=last).try_for_each(still)?;
                still_alone += last - i - 1;
                let taken = steps[i - 1..last].iter();
                taken.map(|(entry, ..)| action(entry).to_owned()).collect()
            }
            Step::Recover => {
                let behind = |serving: &mut Serving<'_>| {
                    let fencing = serving.owner.coverage_mut();
                    coverage.serves_under(fencing.as_deref()).map_err(at(i))?;
                    coverage.advance()?;
                    let mut refused = false;
                    if let Some(&(_, CoverageStep::Fill { k, .. }, _)) = steps.get(i) {
                        let resident = serving.resident();
                        refused = revoked(serving, OBJECT(k - 1)).map_err(at(i + 1))?;
                        if resident != serving.resident() {
                            return Err(at(i + 1)("resident slots".into()));
                        }
                        let fencing = serving.owner.coverage_mut();
                        let serves = coverage.serves_under(fencing.as_deref());
                        serves.map_err(at(i + 1))?;
                        coverage.answered(!refused)?;
                        if !refused {
                            return Err(at(i + 1)("a fill that the successor admits".into()));
                        }
                    }
                    // No page covers this key, so its fill shows that no hold stands behind the call and that a refusal
                    // above is the coverage's. Its publication would wait for the tenure's suffix log, which no step here
                    // opens.
                    match revoked(serving, OBJECT(2)).map_err(at(coverage.reached()))? {
                        false => Ok(refused),
                        true => Err(at(coverage.reached())(
                            "the fill of an uncovered key is refused".into(),
                        )),
                    }
                };
                let refused = preserve.recover(after, behind).map_err(at(i))??;
                let mut acts = vec![name.to_owned()];
                if refused {
                    still(i + 1)?;
                    still_alone += 1;
                    acts.push("refusedFill".into());
                }
                acts
            }
            Step::Lose => {
                coverage.lose()?;
                preserve.take(own, (before, after), ruled).map_err(at(i))?;
                vec![name.to_owned()]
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
                vec![name.to_owned()]
            }
        };
        if driver != Driver::CoverUnread {
            // The other half acted on the same store behind this one's comparison.
            coverage.agree()?;
            if coverage.reached() != taken.len() + acts.len() {
                return Err(at(i)("the two drivers stand at different steps".into()));
            }
        }
        for act in acts {
            let i = taken.len() + 1;
            stepped(&states[i], i, &act).map_err(at(i))?;
            taken.push(act);
        }
    }
    match preserve.compared() + still_alone == states.len() {
        true => Ok(taken),
        false => Err("compared states".into()),
    }
}

fn stepped(st: &Value, turn: usize, act: &str) -> Result<(), String> {
    match (st["turn"] == turn, st["act"] == act) {
        (true, true) => Ok(()),
        (false, _) => Err("turn".into()),
        _ => Err(format!("the world took {act}")),
    }
}

/// Whether the serving tenure refuses the bytes of a fill of object `n` as revoked, behind a reservation that it
/// admits, and takes none of them. A fill that it admits takes the whole payload. The fill ends here either way.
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
    let payload = content(n, first(n));
    let received = (serving.owner).receive_fill(&mut fill, &payload, &mut budget);
    let bytes = fill.received();
    fill.abort();
    match received {
        Ok(count) if count == payload.len() && count as u64 == bytes => Ok(false),
        Err(ReceiveError::Revoked) if bytes == 0 => Ok(true),
        ended => Err(format!("fill {ended:?} behind {bytes} bytes")),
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

/// Each committed trace agrees with the world at its initial state and after each step, 72 together, but for the values and
/// the states that the module doc names, and its witness holds at its last state and at no earlier one.
#[test]
fn committed_join_traces_replay() {
    let mut counts = BTreeMap::new();
    for run in &RUNS {
        let taken = replay(run, run.json, Driver::Faithful);
        let taken = taken.unwrap_or_else(|error| panic!("{}: {error}", run.witness));
        assert_eq!(taken.len(), run.steps, "{}", run.witness);
        let trace = replay_trace::opened::<i64>(run.json, MODELS[0].1, "joins").unwrap();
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
}

/// A driver that departs from the table at one step disagrees at the state of that step, and a recovery under a
/// fencing that knows no cover at the `recover`.
#[test]
fn a_driver_that_departs_at_one_step_fails_at_a_named_state() {
    const ACKED: &str = "witnessAckedExcludedRetained";
    const FAILED: &str = "witnessFailedCasRetained";
    let mut failed = Vec::new();
    for (witness, driver, error) in [
        (ACKED, Driver::RemovedAtCommit, "state 7: resident slots"),
        (ACKED, Driver::RemovalDropped, "state 8: resident slots"),
        (ACKED, Driver::UnitReturned, "state 8: free payload units"),
        (
            ACKED,
            Driver::CoverUnread,
            "state 18: recovered entries, {0, 1} read",
        ),
        (FAILED, Driver::StaleTaken, "state 13: page 0"),
        (
            ACKED,
            Driver::PagesAhead,
            "state 11: a page read ahead of the preempt",
        ),
        (ACKED, Driver::ReplacedEarly, "state 18: free bytes"),
        (
            FAILED,
            Driver::ReplacedEarly,
            "state 17: recover: the hold on fills",
        ),
        (
            FAILED,
            Driver::ReplacedDropped,
            "state 17: recover: a standing hold",
        ),
    ] {
        let ended = replay(run(witness), run(witness).json, driver);
        if ended.as_ref().err().map(String::as_str) != Some(error) {
            failed.push(format!("{driver:?}: {ended:?}"));
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// The driver passes over one read that the trace does not take: the takeover's read of the key one past the record's
/// page count, once in the call, behind the call's last page write and where that key holds no page that a tenure
/// wrote. Four departures each fail the replay at the read that the trace does not take. A takeover that also reads
/// the key behind that one, a store that holds a page the first tenure fenced under the key, and a takeover that
/// reads the key a second time each fail ahead of the first reply, state 16 of the trace. A takeover that reads the
/// key ahead of its first page read fails ahead of the `fence` step, state 11: the takeover reads its pages behind
/// its preempt, and the driver takes that step at the first page read.
///
/// A driver that passed over every read past the count replays the first row whole and the third, and in the
/// second it meets the takeover's own refusal of the fenced page in the place of the read's state. One that passed
/// over that key's read wherever it stands in the call replays the fourth row, and one that passed over it as often
/// as it comes replays the third.
#[test]
fn a_read_past_the_page_count_fails_the_replay_but_for_the_fence_s_read_of_an_unwritten_key() {
    const ACKED: &str = "witnessAckedExcludedRetained";
    for (driver, error) in [
        (
            Driver::FurtherRead,
            "state 16: a read of page 3 that the trace does not take",
        ),
        (
            Driver::PastFenced,
            "state 16: a read of page 2 that the trace does not take",
        ),
        (
            Driver::SecondRead,
            "state 16: a read of page 2 that the trace does not take",
        ),
        (
            Driver::EarlyRead,
            "state 11: a read of page 2 that the trace does not take",
        ),
    ] {
        let ended = replay(run(ACKED), run(ACKED).json, driver);
        assert_eq!(ended.err().as_deref(), Some(error), "{driver:?}");
    }
}

/// The variable `name` of either model in a joint state as Quint wrote it.
fn of<'v>(state: &'v mut Value, name: &str) -> &'v mut Value {
    &mut state[format!("joinsCase::{name}")]
}

/// The value of the first entry of the map `map`.
fn first_of(map: &mut Value) -> &mut Value {
    &mut map["#map"][0][1]
}

macro_rules! rows {
    ($($witness:ident, $i:literal, $component:literal: $edit:expr;)*) => {
        &[$(($witness, $i, $component, $edit)),*]
    };
}

fn empty() -> Value {
    set(&[])
}

/// Each edit of one recorded variable, made alone, fails its trace at the state it changes, on the component that the
/// variable is compared by. The rows edit the variables of the coverage model, the projection's own two and, of the
/// preservation model, those that this projection moves or excepts. That model's own replay edits the others.
#[test]
fn an_altered_joint_trace_fails_at_the_state_it_changes() {
    type Edit = fn(&mut Value);
    const ACKED: &str = "witnessAckedExcludedRetained";
    const REFUSES: &str = "witnessSuccessorRefusesAcked";
    const LOST: &str = "witnessLostReplyExcluded";
    let rows: &[(&str, usize, &str, Edit)] = rows![
        ACKED, 1, "turn": |st| st["turn"] = int(2);
        ACKED, 7, "the world took commit": |st| st["act"] = "apply".into();
        ACKED, 7, "page 0": |st| first_of(of(st, "C::pages"))["entries"] = empty();
        ACKED, 7, "commits of page 0": |st| first_of(of(st, "C::results"))["ok"] = false.into();
        ACKED, 3, "fenced pages of tenure 1": |st| *first_of(of(st, "C::fenced")) = empty();
        ACKED, 8, "known pages of tenure 1": |st| first_of(first_of(of(st, "C::known")))["ver"] = int(1);
        ACKED, 6, "covered set of tenure 1": |st| first_of(of(st, "C::cov"))["entries"] = empty();
        ACKED, 6, "requests in flight": |st| *of(st, "C::inflight") = empty();
        ACKED, 7, "requests awaiting a reply": |st| *of(st, "C::pending") = empty();
        ACKED, 8, "acknowledgments": |st| *of(st, "C::acks") = empty();
        ACKED, 8, "adoptions": |st| *of(st, "C::adoptions") = empty();
        ACKED, 8, "count of requests": |st| *of(st, "C::nextId") = int(5);
        ACKED, 1, "admitted fill": |st| *of(st, "C::resident") = empty();
        ACKED, 1, "withdrawal of tenure 1": |st| *of(st, "C::withdrawn") = set(&[1]);
        ACKED, 6, "re-reads behind a size rejection": |st| *of(st, "C::oversized") = of(st, "C::inflight").clone();
        LOST, 8, "re-reads behind a failed condition": |st| *of(st, "C::stale") = empty();
        REFUSES, 19, "refused fills": |st| *of(st, "C::refused") = empty();
        ACKED, 7, "acknowledged and covered entries": |st| of(st, "P::st")["covered"] = empty();
        ACKED, 8, "acknowledged and covered entries": |st| of(st, "P::st")["acked"] = empty();
        ACKED, 8, "quarantined payload units": |st| of(st, "P::st")["quar"] = empty();
        ACKED, 3, "capture event": |st| *of(st, "P::ev") = "captureRefused".into();
        ACKED, 18, "recovered entries, {1} read": |st| of(st, "P::st")["recovered"] = empty();
        REFUSES, 18, "free row slots": |st| of(st, "P::st")["free"] = empty();
        ACKED, 8, "journal position": |st| of(st, "P::st")["lsn"] = int(1);
        ACKED, 8, "journal position": |st| of(st, "P::st")["lsn"] = int(i64::MAX);
        // The model then leaves no entry out, and the storage still holds the unit of the one it left out.
        ACKED, 18, "free bytes": |st| of(st, "P::st")["covered"] = empty();
        ACKED, 14, "a step of the preservation model": |st| of(st, "P::st")["free"] = empty();
        REFUSES, 19, "a step of the preservation model": |st| *first_of(&mut of(st, "P::st")["live"]) = int(1);
        ACKED, 12, "fenced pages of tenure 2": |st| of(st, "C::fenced")["#map"][1][1] = set(&[0]);
        ACKED, 16, "fenced pages of tenure 2": |st| of(st, "C::fenced")["#map"][1][1] = empty();
        ACKED, 17, "covered set of tenure 2": |st| of(st, "C::cov")["#map"][1][1]["entries"] = empty();
        ACKED, 12, "covered set of tenure 1": |st| first_of(of(st, "C::cov"))["entries"] = empty();
        LOST, 12, "re-reads behind a failed condition": |st| *of(st, "C::stale") = empty();
        ACKED, 6, "inflight holds a request twice": |st| {
            let requests = &mut of(st, "C::inflight")["#set"];
            let mut other = requests[0].clone();
            other["at"] = int(9);
            requests.as_array_mut().unwrap().push(other);
        };
    ];
    let mut failed = Vec::new();
    for (witness, i, component, edit) in rows {
        let edited =
            replay_trace::edited(run(witness).json, |trace| edit(&mut trace["states"][*i]));
        let ended = replay(run(witness), &edited, Driver::Faithful);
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
        replay(run, &altered, Driver::Faithful).unwrap_err()
    };
    for (member, error) in [
        ("model_sha256", "fixture model digest"),
        ("coverage_sha256", "fixture coverage_sha256"),
        ("preserve_sha256", "fixture preserve_sha256"),
    ] {
        let other = digest(b"another text");
        assert_eq!(
            refused(&|record| record[member] = other.clone().into()),
            error
        );
    }
    assert_eq!(
        refused(&|record| record["steps"] = 16.into()),
        "fixture length"
    );
    for entry in ["commit", "fill(2)", "apply(x)", "lose(1)", ""] {
        let failed = refused(&|record| record["recipe"][2] = entry.into());
        assert_eq!(failed, "state 3: recipe", "{entry}");
    }
    // A recipe that reads whole, with as many states: another run's, this one's without its last step, and one entry of
    // it in another form.
    let other = "fixture recipe of another run";
    let acked = self::run("witnessAckedExcludedRetained").json;
    assert_eq!(replay(run, acked, Driver::Faithful).unwrap_err(), other);
    let cut = replay_trace::edited(run.json, |trace| {
        trace["states"].as_array_mut().unwrap().pop();
        let record = &mut trace["#meta"]["joins"];
        record["recipe"].as_array_mut().unwrap().pop();
        record["steps"] = 16.into();
    });
    assert_eq!(replay(run, &cut, Driver::Faithful).unwrap_err(), other);
    assert_eq!(
        refused(&|record| record["recipe"][2] = "capture()".into()),
        other
    );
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
    let declared = RUNS.iter().map(|run| run.witness.to_owned()).collect();
    assert_eq!(
        replay_trace::written(traces.path()),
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
        let taken = replay(run, &generated, Driver::Faithful);
        let taken = taken.unwrap_or_else(|error| panic!("{}: {error}", run.witness));
        steps += taken.len();
    }
    println!(
        "core replay: traces={} actions={steps} agreement=all",
        RUNS.len()
    );
}
