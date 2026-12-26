//! Replays the coverage model's committed traces against the coverage client, the [`Fencing`] of two tenures over one
//! store.
//!
//! Each trace under `coverage_replay_fixtures` is one run of the coverage family, its recipe as the unchanged
//! `quint/coverage.qnt` takes it from a start with every page unfenced: fifteen traces of 215 steps. The replay
//! drives every step and compares the client and the store with the trace's state at the initial state and after
//! each step.
//!
//! The world is one store double that holds a shard record of two coverage pages, each capped at one entry, and two
//! tenures, each a fencing under a session of its own with a client of its own. Tenure 1's session is below tenure
//! 2's. Model key `k` is a key of page `(k - 1) % 2`, and its version is version 1.
//!
//! # The driver
//!
//! | Model step | Calls |
//! | --- | --- |
//! | `fence(t, p)`, then its `apply` and its `reply` or `timeout` | one [`Fencing::fence`], whose read is the first of the three steps, whose write is the second and whose return is the third |
//! | `fence(t, p)` that finds a newer fence | one [`Fencing::fence`], which ends at its read |
//! | `invalidate(t, k, v)` | [`Fencing::cover_begin`], which returns the page request |
//! | a cover's `apply` or `reject` | [`PageRequest::run`] |
//! | a cover's `reply` or `timeout` | [`Fencing::cover_end`] of what the run returned |
//! | `reread(t, p)`, `saturate(r)` | the run of the re-read that `cover_end` returned, then `cover_end` |
//! | `fill(t, k, v)` | [`Fencing::admits`] |
//!
//! A request's run brings the store's reply with it, so the driver arms the store ahead of the write where the trace
//! ends the request with a `timeout`. A `reject` is the store's size rule under a limit lowered for that one run.
//! Two traces take steps of tenure 1 inside a fence call of tenure 2. The store of a tenure's client,
//! [`Interleaving`], takes them there, behind the call's read and behind its write, so every state inside a fence
//! call is compared in its place. Inside its own call a tenure stands as it was read ahead of the call.
//!
//! # What is compared
//!
//! - From the store: each page's fence, version, entries and saturation, and its count of commits.
//! - From each tenure's fencing: the pages it fenced and the value it knows of each; the keys its coverage covers, the
//!   pages it covers whole, read through one further key a page, and its entries; its withdrawal; and the keys whose
//!   fill it admits, which are the uncovered ones once every page is fenced and none before that or behind a
//!   withdrawal.
//! - The decision at each `fill`, and the fills refused so far.
//! - What the calls returned: `Done` exactly where the model acknowledges a cover or adopts a fence, held under the
//!   entry and the id that the driver keeps for the call; the covers that wait for the store or for their reply, and
//!   the count of requests; and the re-reads behind a failed condition and behind a size rejection. A fence's request
//!   is the driver's own entry, to which the call's write holds the client.
//! - Each write as the store received it: its page, the version it conditions on and its value. A request that a trace
//!   leaves in flight runs behind the last state for this comparison alone.
//!
//! Three numbers stand under an offset: a page starts at version 1 where the model starts at 0, a fence is compared as
//! its tenure's place among the sessions, and an unfenced page has no known value where the model holds the empty
//! page. A tenure's mark for a re-read is compared while the tenure is live, since the model leaves it standing behind
//! a withdrawal, where no action reads it.
//!
//! On these traces the model and the client differ at two places, which [`RULED`] names; the replay holds the client
//! to the model's set less the one pair named there. The model marks a page for a re-read at a coverage write's
//! timeout, where the client answers [`Cover::Unresolved`], keeps its basis and re-reads behind a failed condition or
//! a size rejection alone. The model keeps a page's entries in a tenure's coverage beside the page's saturation, where
//! the client removes them; the covered keys and the saturated pages agree there.
//!
//! # What is not compared or reached
//!
//! `resident` is read at a `fill` alone, since the client keeps no resident set: the eviction at an `invalidate` is
//! the owner's and has no tie to code here. The client holds no kind of a fence request, so a first fence and a
//! confirming one are compared as one kind. `succeeded`, `timedOut`, `prevCov` and `turn` are compared nowhere, and
//! `results` through the commits alone.
//!
//! No trace takes a re-read behind a timeout; a `timeout` ahead of the store's application or behind a write that
//! failed its condition; a `reject` whose reply is lost or whose request stands over an earlier version than the page's;
//! a re-read behind a size rejection that finds a newer fence; an INVALIDATE of tenure 2, of a tenure with a page
//! unfenced or on a page the tenure knows saturated; or a fence of a page the store holds saturated. No trace holds two
//! covers of one tenure in flight, where the model awaits a reply for each page and the client one for each fencing, or
//! a second entry on a page behind an unknown outcome, where the client saturates the page in memory and the model does
//! not. [`Fencing::fence_all`], which reads every page ahead of its first write, is not driven. The model has no
//! recovery step, so no trace reaches a warm load.

macro_rules! unit_test {
    ($($test:tt)*) => { $crate::library_unit_test! { $($test)* } };
}

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::RangeInclusive;
use std::rc::Rc;

use serde_json::Value;

use super::capture_replay_tests::{empty, int, parsed};
use super::keyops_replay_tests::altered;
use super::page_coverage::{
    ACK_ON_UNKNOWN, Cover, Fencing, Interval, PageReply, PageRequest, Progress, SHRINKS, Withdraw,
    decode_entries, page_len,
};
use super::store::sim::{Arm, MemLog, Recorder, Request, Shared};
use super::store::{Client, Item, Key, Outcome, Store, Unavailable, Version, Write};
use super::store_tests::{client, record, shard};
use super::{CacheVersion, session_at};
use crate::failover::records::{CoveragePage, Namespace, Record, ShardRecord};

macro_rules! runs {
    ($($name:literal: $steps:literal;)*) => {
        [$((
            $name,
            include_str!(concat!("coverage_replay_fixtures/", $name, ".itf.json")),
            $steps,
        )),*]
    };
}

static RUNS: [(&str, &str, usize); 15] = runs![
    "successorRefusesAckedFill": 16;
    "successorRefusesAckedFillsOnBothPages": 20;
    "coverLosesToSuccessorFence": 16;
    "confirmAfterFenceTimeout": 6;
    "newerFenceWithdraws": 4;
    "saturationCoveredInFlight": 10;
    "ackBeforeSuccessorFence": 12;
    "successorFenceBeforeCover": 13;
    "rereadAfterCondition": 16;
    "saturateAfterReject": 12;
    "carryAfterConfirm": 19;
    "fenceLosesRace": 19;
    "successorRefusesFillOfAckedResident": 17;
    "successorAdmitsUncoveredKey": 18;
    "fencedBeforeFirstFill": 17;
];
/// The steps of the committed traces that take each alternative of the model's `step`.
const TAKEN: [(&str, usize); 9] = [
    ("applyId", 65),
    ("fence", 50),
    ("fill", 12),
    ("invalidate", 17),
    ("rejectId", 1),
    ("replyId", 63),
    ("reread", 3),
    ("saturateId", 1),
    ("timeoutId", 3),
];
/// A trace, its states, the component of one difference between the model and the client that shows there, and the pair
/// that the model's set holds beside the client's.
type Ruled = (
    &'static str,
    RangeInclusive<usize>,
    &'static str,
    (i64, i64),
);
/// The two differences that show on these traces.
const RULED: [Ruled; 3] = [
    ("rereadAfterCondition", 9..=11, REREADS, (1, 0)),
    ("saturateAfterReject", 10..=12, ENTRIES, (1, 1)),
    ("saturationCoveredInFlight", 10..=10, ENTRIES, (1, 1)),
];
const REREADS: &str = "re-reads behind a failed condition";
const ENTRIES: &str = "entries of tenure 1";
const MODEL: &[u8] = include_bytes!("../../../../quint/coverage.qnt");
const PAGES: u16 = 2;
const KEYS: RangeInclusive<i64> = 1..=3;
/// The intervals of one key that a page may hold; no trace gives a key a second one.
const INTERVALS: usize = 4;

/// How the replay drives the client: as the table of the module doc says, or with the one call a control drops.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Driver {
    Faithful,
    /// An `invalidate` step makes no call.
    CoverDropped,
    /// A `reread` step makes no call.
    RereadDropped,
    /// A `saturate` step makes no call.
    SaturationDropped,
}

/// A page value under the model's numbering.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Deserialize)]
struct Page {
    fence: i64,
    ver: i64,
    entries: BTreeSet<(i64, i64)>,
    sat: bool,
}

impl Page {
    /// The model's value for `value` at `version`. A fence, a key or an interval that the model has no value for
    /// reads -1, which no state of the model holds.
    fn of(value: &CoveragePage, version: Version) -> Self {
        let fences = [0, session(1).get(), session(2).get()];
        let fence = fences.iter().position(|fence| *fence == value.fence);
        let entries = decode_entries(&value.entries);
        let entries = entries.map(|held| held.iter().map(|(key, at)| pair(key, *at)).collect());
        Self {
            fence: fence.map_or(-1, |place| place as i64),
            ver: version.get() as i64 - 1,
            entries: entries.unwrap_or_else(|| BTreeSet::from([(-1, -1)])),
            sat: value.saturated,
        }
    }
}

/// The model's pair for the versions `at` of `key`.
fn pair(key: &[u8; 32], at: Interval) -> (i64, i64) {
    let k = KEYS.into_iter().find(|k| object(*k) == *key);
    let v = (at.low() == at.high()).then_some(at.low().0 as i64);
    (k.unwrap_or(-1), v.unwrap_or(-1))
}

/// The key that the model's key `k` stands for, on page `(k - 1) % 2`.
fn object(k: i64) -> [u8; 32] {
    let mut key = [k as u8; 32];
    key[..8].copy_from_slice(&(k as u64 - 1).to_le_bytes());
    key
}

/// A key of page `p` that no step names, so a coverage covers it exactly where it holds the page saturated.
fn further(p: u16) -> [u8; 32] {
    object(5 - i64::from(p))
}

/// The session of tenure `t`, which the model counts from 1.
fn session(t: i64) -> super::Session {
    session_at(record().generation.get(), t as u32 - 1)
}

#[derive(Debug, Clone, serde::Deserialize)]
struct Cov {
    entries: BTreeSet<(i64, i64)>,
    sat: BTreeSet<i64>,
}

#[derive(Debug, Clone, serde::Deserialize)]
struct Req {
    id: i64,
    t: i64,
    kind: String,
    page: i64,
    at: i64,
    value: Page,
}

#[derive(Debug, Clone, serde::Deserialize)]
struct Decided {
    ok: bool,
    p: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, serde::Deserialize)]
struct Ack {
    t: i64,
    k: i64,
    v: i64,
    id: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, serde::Deserialize)]
struct Adoption {
    t: i64,
    p: i64,
    basis: i64,
}

/// The variables of a model state that the replay reads.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct State {
    pages: BTreeMap<i64, Page>,
    inflight: Vec<Req>,
    results: BTreeMap<i64, Decided>,
    pending: Vec<Req>,
    next_id: i64,
    fenced: BTreeMap<i64, BTreeSet<i64>>,
    cov: BTreeMap<i64, Cov>,
    known: BTreeMap<i64, BTreeMap<i64, Page>>,
    stale: BTreeSet<(i64, i64)>,
    oversized: Vec<Req>,
    withdrawn: BTreeSet<i64>,
    resident: BTreeSet<(i64, i64, i64)>,
    refused: BTreeSet<(i64, i64, i64)>,
    acks: BTreeSet<Ack>,
    adoptions: BTreeSet<Adoption>,
}

impl State {
    /// The model state `state`, or the variable that is missing or outside its type.
    fn read(state: &Value) -> Result<Self, String> {
        let own = |(name, value): (&String, &Value)| {
            let name = name.strip_prefix("coverageCase::coverage::")?;
            Some((name.to_owned(), value.clone()))
        };
        let variables = state.as_object().ok_or("model state")?.iter();
        let variables: serde_json::Map<_, _> = variables.filter_map(own).collect();
        serde_json::from_value(variables.into()).map_err(|error| format!("model state: {error}"))
    }
}

/// One step of a recipe. A request goes by the model's id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Fence { t: i64, p: u16 },
    Invalidate { t: i64, k: i64, v: i64 },
    Reread { t: i64, p: u16 },
    Fill { t: i64, k: i64, v: i64 },
    Apply(i64),
    Reject(i64),
    Reply(i64),
    Timeout(i64),
    Saturate(i64),
}

impl Step {
    /// The step of `action` with `arguments`, over the model's tenures, pages, keys and version.
    fn parse(action: &str, arguments: &str) -> Option<Self> {
        let arguments = arguments.split(", ").map(str::parse);
        let arguments: Vec<i64> = arguments.collect::<Result<_, _>>().ok()?;
        Some(match (action, &arguments[..]) {
            ("fence", &[t @ 1..=2, p @ 0..=1]) => Self::Fence { t, p: p as u16 },
            ("reread", &[t @ 1..=2, p @ 0..=1]) => Self::Reread { t, p: p as u16 },
            ("invalidate", &[t @ 1..=2, k @ 1..=3, v @ 1]) => Self::Invalidate { t, k, v },
            ("fill", &[t @ 1..=2, k @ 1..=3, v @ 1]) => Self::Fill { t, k, v },
            ("applyId", &[id]) => Self::Apply(id),
            ("rejectId", &[id]) => Self::Reject(id),
            ("replyId", &[id]) => Self::Reply(id),
            ("timeoutId", &[id]) => Self::Timeout(id),
            ("saturateId", &[id]) => Self::Saturate(id),
            _ => return None,
        })
    }

    /// Whether the step is the store's or the host's part of request `id`.
    fn is_of(self, id: i64) -> bool {
        matches!(self, Self::Apply(of) | Self::Reject(of) | Self::Reply(of) | Self::Timeout(of) if of == id)
    }
}

/// The action and the step of each recipe entry, whose action is the one Quint recorded for the state it leads to.
fn steps(trace: &Value) -> Result<Vec<(String, Step)>, String> {
    let recipe = trace["#meta"]["coverage"]["recipe"].as_array().unwrap();
    let step = |(i, entry): (usize, &Value)| {
        let (action, rest) = entry.as_str()?.split_once('(')?;
        let taken = trace["states"][i + 1]["mbt::actionTaken"] == action;
        let step = Step::parse(action, rest.strip_suffix(')')?)?;
        taken.then(|| (action.to_owned(), step))
    };
    let steps = recipe.iter().enumerate();
    let steps = steps.map(|at| step(at).ok_or_else(|| format!("state {}: recipe", at.0 + 1)));
    steps.collect()
}

/// The store of one tenure's client. For the length of a fence call of that tenure it holds the replay, compares the
/// model's states inside the call and takes the other tenure's steps there: behind the call's read, and behind its
/// write ahead of the reply. A [`hooked`](super::store::sim::hooked) store runs one closure at one place, and each
/// fence call that writes has a state at both.
struct Interleaving {
    store: Recorder,
    replay: Rc<RefCell<Option<Replay>>>,
}

impl Interleaving {
    /// Hands the replay to `take` where a fence call is on its way, and keeps the first failure for the call's end.
    fn inside(&self, take: impl FnOnce(&mut Replay) -> Result<(), String>) {
        let mut replay = self.replay.borrow_mut();
        if let Some(replay) = replay.as_mut().filter(|replay| replay.failed.is_none()) {
            replay.failed = take(replay).err();
        }
    }
}

impl Store for Interleaving {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        let read = self.store.read(key);
        self.inside(Replay::fence_read);
        read
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        let outcome = self.store.write(key, write);
        self.inside(Replay::fence_written);
        outcome
    }

    fn namespace(&self) -> Namespace {
        self.store.namespace()
    }
}

/// One tenure: its fencing, its client and the place where its store finds the replay.
struct Tenure {
    fencing: Fencing,
    client: Client<Interleaving, MemLog>,
    inside: Rc<RefCell<Option<Replay>>>,
}

/// What a tenure's fencing shows of itself.
#[derive(Clone)]
struct Seen {
    /// Each page's known value, `None` while the page is unfenced.
    known: [Option<Page>; PAGES as usize],
    covered: BTreeSet<(i64, i64)>,
    saturated: BTreeSet<i64>,
    entries: BTreeSet<(i64, i64)>,
    /// The keys whose fill at version 1 the fencing admits, asked at each state and not at a `fill` alone.
    admits: BTreeSet<(i64, i64)>,
    /// The answer to a fence of a page past the shard's last, which the fencing gives without a request: the
    /// withdrawal it latched, or [`Withdraw::NoPage`] while it is live.
    latched: Withdraw,
}

impl Tenure {
    fn new(t: i64, record: &ShardRecord, store: &Recorder) -> Self {
        let inside = Rc::new(RefCell::new(None));
        let store = Interleaving {
            store: store.clone(),
            replay: Rc::clone(&inside),
        };
        Self {
            fencing: Fencing::new(record, &session(t), INTERVALS).unwrap(),
            client: Client::open(store, MemLog::default()).unwrap(),
            inside,
        }
    }

    fn seen(&mut self) -> Seen {
        let coverage = self.fencing.partial();
        let covers = |key: [u8; 32]| coverage.covers(&key, CacheVersion(1));
        let admits = |k: &i64| self.fencing.admits(&object(*k), CacheVersion(1));
        let held = |k: i64| {
            let intervals = coverage.intervals_of(&object(k)).into_iter();
            intervals.map(move |at| pair(&object(k), at))
        };
        let known = |p: usize| {
            let read = self.fencing.known(p as u16)?;
            Some(Page::of(read.value(), read.version()))
        };
        Seen {
            known: std::array::from_fn(known),
            covered: KEYS
                .filter(|k| covers(object(*k)))
                .map(|k| (k, 1))
                .collect(),
            saturated: (0..PAGES)
                .filter(|p| covers(further(*p)))
                .map(i64::from)
                .collect(),
            entries: KEYS.flat_map(held).collect(),
            admits: KEYS.filter(admits).map(|k| (k, 1)).collect(),
            latched: self.fencing.fence(&mut self.client, PAGES).unwrap_err(),
        }
    }
}

/// A request that the driver holds, under the id the model gives it.
struct Held {
    t: i64,
    page: u16,
    call: Call,
}

/// How far a held request's calls have come. A fence's request is the driver's own entry, made at the call's read: the
/// call's write alone holds the client to it.
enum Call {
    FenceAsks,
    FenceDecided,
    /// The request of a cover of `(k, v)`, which has yet to run.
    CoverAsks((i64, i64), PageRequest),
    /// The reply that a run cover of `(k, v)` brought.
    CoverDecided((i64, i64), PageReply),
}

impl Held {
    /// Whether the store has yet to decide the request.
    fn waits(&self) -> bool {
        matches!(self.call, Call::FenceAsks | Call::CoverAsks(..))
    }

    /// The request as the model lists it: its id, its tenure, its page and whether it is a cover.
    fn listed(&self, id: i64) -> (i64, i64, i64, bool) {
        let cover = matches!(self.call, Call::CoverAsks(..) | Call::CoverDecided(..));
        (id, self.t, i64::from(self.page), cover)
    }
}

/// A re-read that waits to run behind a cover of `entry`, whose write was rejected on its size or failed its
/// condition.
struct Again {
    t: i64,
    entry: (i64, i64),
    rejected: bool,
    request: PageRequest,
}

/// Whether `request` is a re-read, and of which kind: `Some(true)` behind a size rejection and `Some(false)` behind a
/// failed condition. The request's fields are the client's own, and its debug text shows them.
fn rereads(request: &PageRequest) -> Option<bool> {
    let shown = format!("{request:?}");
    let kind = shown.split_once("op: Reread { saturate: ");
    assert!(kind.is_some() || shown.contains("op: Write {"), "{shown}");
    kind.map(|(_, kind)| kind.starts_with("true"))
}

/// One trace under replay: the world, what the driver holds of it, and the model's states.
struct Replay {
    name: String,
    driver: Driver,
    states: Vec<State>,
    steps: Vec<(String, Step)>,
    /// The index of the state reached.
    at: usize,
    store: Shared,
    /// The requests that the two tenures' clients sent since the driver last took them.
    requests: Recorder,
    /// The tenures, without the one whose fence call is on its way.
    tenures: [Option<Tenure>; 2],
    /// Each tenure as the last comparison ahead of its fence call read it, and as the present one reads it otherwise.
    seen: [Seen; 2],
    /// The writes asked for so far, which the model numbers from 1.
    issued: i64,
    held: BTreeMap<i64, Held>,
    /// The re-reads that wait to run, each under the id of the cover it follows.
    again: BTreeMap<i64, Again>,
    refused: BTreeSet<(i64, i64, i64)>,
    acks: BTreeSet<Ack>,
    adoptions: BTreeSet<Adoption>,
    /// The first failure inside the fence call on its way.
    failed: Option<String>,
}

impl Replay {
    fn new(name: &str, trace: &Value, driver: Driver) -> Result<Self, String> {
        let steps = steps(trace)?;
        let states = trace["states"].as_array().unwrap().iter().map(State::read);
        let record = ShardRecord {
            page_cap: u32::try_from(page_len(1)).unwrap().try_into().unwrap(),
            ..record()
        };
        let store = Shared::new();
        client(&store).create_shard(record).unwrap();
        let requests = Recorder::new(&store);
        let mut tenures = [1, 2].map(|t| Tenure::new(t, &record, &requests));
        Ok(Self {
            name: name.into(),
            driver,
            states: states.collect::<Result<_, _>>()?,
            steps,
            at: 0,
            store,
            requests,
            seen: tenures.each_mut().map(Tenure::seen),
            tenures: tenures.map(Some),
            issued: 0,
            held: BTreeMap::new(),
            again: BTreeMap::new(),
            refused: BTreeSet::new(),
            acks: BTreeSet::new(),
            adoptions: BTreeSet::new(),
            failed: None,
        })
    }

    fn next(&self) -> Option<Step> {
        self.steps.get(self.at).map(|(_, step)| *step)
    }

    /// `error` at the state that the next step leads to.
    fn ahead(&self, error: impl std::fmt::Display) -> String {
        format!("state {}: {error}", self.at + 1)
    }

    /// Moves to the state the last step led to and compares the world with it.
    fn reach(&mut self) -> Result<(), String> {
        if self.at + 1 == self.states.len() {
            return Err("the trace ends inside a fence call".into());
        }
        self.at += 1;
        self.agree()
    }

    /// Takes `step`, which is no fence, and compares the world with the state it leads to.
    fn take(&mut self, step: Step) -> Result<(), String> {
        self.act(step).map_err(|error| self.ahead(error))?;
        self.reach()
    }

    fn tenure(&mut self, t: i64) -> Result<&mut Tenure, String> {
        let tenure = self.tenures[t as usize - 1].as_mut();
        tenure.ok_or_else(|| "a step of a tenure inside its own fence call".into())
    }

    /// Whether the next step gives a request an id.
    fn submits(&self) -> bool {
        self.states[self.at + 1].next_id > self.states[self.at].next_id
    }

    /// Whether the next step withdraws a tenure.
    fn withdraws(&self) -> bool {
        self.states[self.at + 1].withdrawn != self.states[self.at].withdrawn
    }

    /// Holds `request`, the write of a cover of `entry`, under the model's next id.
    fn hold(&mut self, t: i64, entry: (i64, i64), request: PageRequest) {
        self.issued += 1;
        let page = request.page();
        let call = Call::CoverAsks(entry, request);
        self.held.insert(self.issued, Held { t, page, call });
    }

    fn act(&mut self, step: Step) -> Result<(), String> {
        match step {
            Step::Fence { .. } => Err("a fence inside a fence call".into()),
            Step::Invalidate { .. } if self.driver == Driver::CoverDropped => Ok(()),
            Step::Invalidate { t, k, v } => {
                let version = CacheVersion(v as u64);
                let covered = (object(k), Interval::new(version, version).unwrap());
                match self.tenure(t)?.fencing.cover_begin(&[covered]) {
                    Ok(Some(request)) => self.hold(t, (k, v), request),
                    refused => return Err(format!("cover begin {refused:?}")),
                }
                Ok(())
            }
            Step::Fill { t, k, v } => {
                let admits = self
                    .tenure(t)?
                    .fencing
                    .admits(&object(k), CacheVersion(v as u64));
                let fill = (t, k, v);
                if !admits {
                    self.refused.insert(fill);
                }
                match self.states[self.at + 1].resident.contains(&fill) == admits {
                    true => Ok(()),
                    false => Err("admitted fill".into()),
                }
            }
            Step::Apply(id) => self.run(id, None),
            Step::Reject(id) => self.run(id, Some(page_len(0))),
            Step::Reply(id) | Step::Timeout(id) => match self.held.remove(&id) {
                Some(Held {
                    t,
                    call: Call::CoverDecided(entry, reply),
                    ..
                }) => self.end(step, (t, id, entry), reply),
                _ => Err(format!("no reply to request {id}")),
            },
            Step::Reread { .. } if self.driver == Driver::RereadDropped => Ok(()),
            Step::Reread { t, p } => {
                let mut again = self.again.iter();
                let waits = again.find(|(_, again)| (again.t, again.request.page()) == (t, p));
                self.reread(step, waits.map(|(id, _)| *id))
            }
            Step::Saturate(_) if self.driver == Driver::SaturationDropped => Ok(()),
            Step::Saturate(id) => self.reread(step, Some(id)),
        }
    }

    /// Schedules a lost reply for the write that follows, where the trace ends request `id` with a `timeout`.
    fn arm(&self, id: i64) {
        let mut ahead = self.steps[self.at..].iter();
        if ahead.any(|(_, step)| *step == Step::Timeout(id)) {
            self.store.schedule(Arm::Timeout { commit: true });
        }
    }

    /// Runs the write of cover `id`, under the store's size limit `limit` where one is given.
    fn run(&mut self, id: i64, limit: Option<usize>) -> Result<(), String> {
        let Some(Held {
            t,
            page,
            call: Call::CoverAsks(entry, request),
        }) = self.held.remove(&id)
        else {
            return Err(format!("no request {id} waits for the store"));
        };
        self.arm(id);
        let standing = self.store.0.borrow().limit;
        self.store.0.borrow_mut().limit = limit.unwrap_or(standing);
        let reply = request.run(&mut self.tenure(t)?.client);
        self.store.0.borrow_mut().limit = standing;
        let call = Call::CoverDecided(entry, reply);
        self.held.insert(id, Held { t, page, call });
        self.wrote(id)
    }

    /// Compares the one write that the clients sent since the last look with request `id` as the state reached holds
    /// it in flight: its page, the version it conditions on and its value.
    fn wrote(&self, id: i64) -> Result<(), String> {
        let mut in_flight = self.states[self.at].inflight.iter();
        let asked = in_flight.find(|req| req.id == id);
        let sent = self.requests.take().into_iter();
        let writes: Vec<_> = sent
            .filter(|sent| matches!(sent, Request::Write(..)))
            .collect();
        let agrees = match (asked, &writes[..]) {
            (Some(asked), [Request::Write(key, Write::Exact { expect, value })]) => {
                let value = CoveragePage::decode(value).unwrap();
                *key == Key::Page(shard(), asked.page as u16)
                    && expect.get() as i64 - 1 == asked.at
                    && Page::of(&value, expect.next().unwrap()) == asked.value
            }
            _ => false,
        };
        agrees
            .then_some(())
            .ok_or_else(|| format!("write of request {id}"))
    }

    /// Hands `reply` to the fencing for the cover `id` of tenure `t` and entry `(k, v)`, and keeps what the call
    /// returned: an acknowledgment, the cover's next write or its re-read. An ended cover answers a lost reply
    /// [`Cover::Unresolved`] and an accepted re-read [`Cover::Rebased`], and a withdrawing step answers with a newer
    /// fence; every other answer is refused here, since the fencing keeps no trace of some.
    fn end(
        &mut self,
        step: Step,
        (t, id, (k, v)): (i64, i64, (i64, i64)),
        reply: PageReply,
    ) -> Result<(), String> {
        let withdraws = self.withdraws();
        match self.tenure(t)?.fencing.cover_end(reply) {
            Ok(Cover::Done) => {
                self.acks.insert(Ack { t, k, v, id });
            }
            Ok(Cover::Next(request)) => match rereads(&request) {
                Some(rejected) => {
                    let entry = (k, v);
                    self.again.insert(
                        id,
                        Again {
                            t,
                            entry,
                            rejected,
                            request,
                        },
                    );
                }
                None => self.hold(t, (k, v), request),
            },
            Ok(Cover::Unresolved) if matches!(step, Step::Timeout(_)) => {}
            Ok(Cover::Rebased) if matches!(step, Step::Reread { .. }) && !withdraws => {}
            Err(Withdraw::NewerFence { .. }) if withdraws => {}
            answer => return Err(format!("cover end {answer:?}")),
        }
        Ok(())
    }

    /// Runs the re-read that follows cover `id` and hands its reply to the fencing.
    fn reread(&mut self, step: Step, id: Option<i64>) -> Result<(), String> {
        let waits = id.and_then(|id| Some((id, self.again.remove(&id)?)));
        let Some((
            id,
            Again {
                t, entry, request, ..
            },
        )) = waits
        else {
            return Err("no re-read waits".into());
        };
        let reply = request.run(&mut self.tenure(t)?.client);
        self.end(step, (t, id, entry), reply)
    }

    /// Makes the fence call that the next step opens, with the replay in the hands of the tenure's store for the
    /// call's length.
    fn fence(mut self, t: i64, page: u16) -> Result<Self, String> {
        let (id, at) = (self.issued + 1, t as usize - 1);
        let mut tenure = self.tenures[at]
            .take()
            .expect("no fence call is on its way");
        let inside = Rc::clone(&tenure.inside);
        inside.replace(Some(self));
        let fenced = tenure.fencing.fence(&mut tenure.client, page);
        let mut replay = inside
            .take()
            .expect("the call leaves the replay with the store");
        replay.tenures[at] = Some(tenure);
        if let Some(failed) = replay.failed.take() {
            return Err(failed);
        }
        match (replay.held.remove(&id).map(|held| held.call), fenced) {
            (Some(Call::FenceDecided), Ok(Progress::Done)) => {
                let p = i64::from(page);
                replay.adoptions.insert(Adoption { t, p, basis: id });
            }
            (Some(Call::FenceDecided), Ok(Progress::Unresolved)) => {}
            (None, Err(Withdraw::NewerFence { .. })) => {}
            (_, answer) => return Err(replay.ahead(format!("fence {answer:?}"))),
        }
        replay.reach()?;
        Ok(replay)
    }

    /// Behind the read of a fence call: the model's `fence` step where it submits a write, and then the steps of the
    /// other tenure up to that write. A `fence` that submits none withdraws, and its state stands behind the call.
    fn fence_read(&mut self) -> Result<(), String> {
        let Some(Step::Fence { t, p: page }) = self.next() else {
            return Err(self.ahead("a second read of a fence call"));
        };
        if !self.submits() {
            return Ok(());
        }
        self.issued += 1;
        let (id, call) = (self.issued, Call::FenceAsks);
        self.held.insert(id, Held { t, page, call });
        self.reach()?;
        self.others(id)?;
        self.arm(id);
        Ok(())
    }

    /// Behind the write of a fence call and ahead of its reply: the model's `apply`, and then the steps of the other
    /// tenure up to the reply.
    fn fence_written(&mut self) -> Result<(), String> {
        let Some(Step::Apply(id)) = self.next() else {
            return Err(self.ahead("a fence write that the trace does not take"));
        };
        self.wrote(id).map_err(|error| self.ahead(error))?;
        let held = self.held.get_mut(&id).expect("the call's own request");
        held.call = Call::FenceDecided;
        self.reach()?;
        self.others(id)
    }

    /// Takes the steps ahead of the next one of request `id`.
    fn others(&mut self, id: i64) -> Result<(), String> {
        while let Some(step) = self.next().filter(|step| !step.is_of(id)) {
            self.take(step)?;
        }
        Ok(())
    }

    /// Compares the world with the model state reached and names the first component that differs.
    fn agree(&mut self) -> Result<(), String> {
        for (tenure, seen) in self.tenures.iter_mut().zip(&mut self.seen) {
            if let Some(tenure) = tenure {
                *seen = tenure.seen();
            }
        }
        let compared = self.stored().into_iter().chain(self.tenured());
        let mut compared = compared.chain(self.returned());
        match compared.find(|(_, agrees)| !agrees) {
            Some((component, _)) => Err(format!("state {}: {component}", self.at)),
            None => Ok(()),
        }
    }

    /// What the client's set `component` is held to where the model's reads `model`: the same set, less the pair that
    /// [`RULED`] names at the state reached. Where the model lacks that pair, the result holds it and the client's set
    /// does not, so a ruled difference that no longer shows fails.
    fn less_ruled(&self, component: &str, model: BTreeSet<(i64, i64)>) -> BTreeSet<(i64, i64)> {
        let here = |(name, states, of, _): &&Ruled| {
            *name == self.name && states.contains(&self.at) && *of == component
        };
        let ruled = RULED.iter().filter(here).map(|(.., pair)| *pair).collect();
        &model ^ &ruled
    }

    /// Each page of the store and its commits: the component's name and whether it agrees with the model state reached.
    fn stored(&self) -> Vec<(String, bool)> {
        let (st, store) = (&self.states[self.at], self.store.0.borrow());
        let mut compared = Vec::new();
        for p in 0..PAGES {
            let (key, at) = (Key::Page(shard(), p), i64::from(p));
            let item = store.current(&key).unwrap();
            let stored = Page::of(&CoveragePage::decode(&item.value).unwrap(), item.version);
            compared.push((format!("page {p}"), st.pages.get(&at) == Some(&stored)));
            // The commit that created the page stands ahead of the model's.
            let commits = st
                .results
                .values()
                .filter(|result| result.ok && result.p == at);
            let agrees = store.commit_count(&key) == commits.count() + 1;
            compared.push((format!("commits of page {p}"), agrees));
        }
        compared
    }

    /// What each tenure's fencing shows, in the form of [`Replay::stored`].
    fn tenured(&self) -> Vec<(String, bool)> {
        let st = &self.states[self.at];
        let mut compared = Vec::new();
        for (t, seen) in (1..).zip(&self.seen) {
            let known = (0..).zip(&seen.known);
            let fenced = known.clone().filter(|(_, page)| page.is_some());
            let fenced: BTreeSet<i64> = fenced.map(|(p, _)| p).collect();
            let known: BTreeMap<i64, Page> = known
                .map(|(p, page)| (p, page.clone().unwrap_or_default()))
                .collect();
            let cov = &st.cov[&t];
            let blocks =
                |k: &i64| cov.entries.contains(&(*k, 1)) || cov.sat.contains(&((k - 1) % 2));
            let covered: BTreeSet<_> = KEYS.filter(blocks).map(|k| (k, 1)).collect();
            let entries = self.less_ruled(&format!("entries of tenure {t}"), cov.entries.clone());
            let withdrawn = st.withdrawn.contains(&t);
            let withdrawal = match withdrawn {
                true => matches!(seen.latched, Withdraw::NewerFence { .. }),
                false => matches!(seen.latched, Withdraw::NoPage { .. }),
            };
            // The model decides a fill of a live tenure that fenced every page, by its covered set.
            let decides = !withdrawn && fenced.len() == usize::from(PAGES);
            let open = KEYS
                .map(|k| (k, 1))
                .filter(|fill| decides && !covered.contains(fill));
            for (what, agrees) in [
                ("fenced pages", st.fenced[&t] == fenced),
                ("known pages", st.known[&t] == known),
                ("covered set", covered == seen.covered),
                ("saturated pages", cov.sat == seen.saturated),
                ("entries", entries == seen.entries),
                ("withdrawal", withdrawal),
                ("admissible fills", open.eq(seen.admits.iter().copied())),
            ] {
                compared.push((format!("{what} of tenure {t}"), agrees));
            }
        }
        compared
    }

    /// What the calls returned and what waits on them, in the form of [`Replay::stored`].
    fn returned(&self) -> Vec<(String, bool)> {
        let st = &self.states[self.at];
        let asked = |requests: &[Req]| -> BTreeSet<_> {
            let listed = |req: &Req| (req.id, req.t, req.page, req.kind == "cover");
            requests.iter().map(listed).collect()
        };
        let pending: BTreeMap<_, _> = self
            .held
            .iter()
            .map(|(id, held)| (held.listed(*id), held.waits()))
            .collect();
        let in_flight = pending.iter().filter(|(_, waits)| **waits);
        let again = |rejected: bool| {
            let again = self.again.iter();
            again.filter(move |(_, again)| again.rejected == rejected)
        };
        let stale: BTreeSet<_> = again(false)
            .map(|(_, again)| (again.t, i64::from(again.request.page())))
            .collect();
        let live = st.stale.iter().filter(|(t, _)| !st.withdrawn.contains(t));
        let live = self.less_ruled(REREADS, live.copied().collect());
        let oversized = st.oversized.iter().map(|req| &req.id);
        let compared = [
            ("refused fills", st.refused == self.refused),
            ("acknowledgments", st.acks == self.acks),
            ("adoptions", st.adoptions == self.adoptions),
            (
                "requests in flight",
                asked(&st.inflight).iter().eq(in_flight.map(|(req, _)| req)),
            ),
            (
                "requests awaiting a reply",
                asked(&st.pending).iter().eq(pending.keys()),
            ),
            ("count of requests", st.next_id == self.issued + 1),
            (REREADS, live == stale),
            (
                "re-reads behind a size rejection",
                oversized.eq(again(true).map(|(id, _)| id)),
            ),
        ];
        compared.map(|(what, agrees)| (what.into(), agrees)).into()
    }
}

/// Replays `json`, the trace of run `name` or an altered copy of it, under `driver`, and returns the action of each
/// of its steps, or the first disagreement with the index of its state.
fn replay(name: &str, json: &str, driver: Driver) -> Result<Vec<String>, String> {
    let trace = parsed(json, "coverage", MODEL)?;
    let mut replay = Replay::new(name, &trace, driver)?;
    replay.agree()?;
    while let Some(step) = replay.next() {
        replay = match step {
            Step::Fence { t, p } => replay.fence(t, p)?,
            step => {
                replay.take(step)?;
                replay
            }
        };
    }
    let left: Vec<i64> = replay.held.keys().copied().collect();
    for id in left {
        let run = replay.run(id, None);
        run.map_err(|error| format!("state {}: {error}", replay.at))?;
    }
    Ok(replay.steps.into_iter().map(|(action, _)| action).collect())
}

/// Each committed trace agrees with the client and the store at its initial state and after each of its steps, 215
/// together, but for the differences of [`RULED`], which show at each of their states. The traces take each of the
/// nine alternatives of the model's `step` as [`TAKEN`] counts them.
#[test]
fn committed_coverage_traces_replay() {
    let mut taken = BTreeMap::new();
    for (name, json, steps) in RUNS {
        let actions = replay(name, json, Driver::Faithful);
        let actions = actions.unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(actions.len(), steps, "{name}");
        for action in actions {
            *taken.entry(action).or_insert(0) += 1;
        }
    }
    let taken: Vec<(&str, usize)> = taken.iter().map(|(a, n)| (a.as_str(), *n)).collect();
    assert_eq!(taken, TAKEN);
    let model = std::str::from_utf8(MODEL).unwrap();
    let (_, step) = model.split_once("  action step = any {\n").unwrap();
    let (step, _) = step.split_once("\n  }\n").unwrap();
    let calls = step
        .lines()
        .filter_map(|line| line.trim_start().strip_prefix("any { "));
    let calls = calls.flat_map(|calls| calls.split("), "));
    let alternatives: BTreeSet<&str> = calls
        .filter_map(|call| Some(call.split_once('(')?.0))
        .collect();
    assert_eq!(alternatives, TAKEN.map(|(action, _)| action).into());
}

/// The disagreement of the trace of run `name`, with `edit` applied to it, under `driver`.
fn failure(name: &str, driver: Driver, edit: impl FnOnce(&mut Value)) -> String {
    let (_, json, _) = RUNS.iter().find(|(run, ..)| *run == name).unwrap();
    replay(name, &altered(json, edit), driver).unwrap_err()
}

/// The variable `name` of state `i` in a trace as Quint wrote it.
fn var<'v>(trace: &'v mut Value, i: usize, name: &str) -> &'v mut Value {
    &mut trace["states"][i][format!("coverageCase::coverage::{name}")]
}

/// Entry `at` of the map `map`, which Quint writes as pairs in key order.
fn of(map: &mut Value, at: usize) -> &mut Value {
    &mut map["#map"][at][1]
}

fn tuple(k: i64, v: i64) -> Value {
    serde_json::json!({ "#tup": [int(k), int(v)] })
}

/// A driver that makes no call for an `invalidate`, a `reread` or a `saturate` disagrees at the state of that step: the
/// entry is missing from the covered set, the tenure has seen no newer fence, and a key beside the entry stays
/// uncovered.
#[test]
fn a_driver_that_drops_a_call_fails_at_the_state_of_that_step() {
    for (name, driver, error) in [
        (
            "successorRefusesAckedFill",
            Driver::CoverDropped,
            "state 7: covered set of tenure 1",
        ),
        (
            "coverLosesToSuccessorFence",
            Driver::RereadDropped,
            "state 16: withdrawal of tenure 1",
        ),
        (
            "saturateAfterReject",
            Driver::SaturationDropped,
            "state 10: covered set of tenure 1",
        ),
    ] {
        assert_eq!(failure(name, driver, |_| ()), error, "{name}");
    }
}

/// The client under each of two planted defects disagrees at a named state: one that acknowledges a cover whose reply
/// was lost, and one whose merge keeps the new entry alone, so a second entry does not saturate the page.
#[test]
fn a_client_with_a_planted_defect_fails_at_a_named_state() {
    for (plant, name, error) in [
        (
            &ACK_ON_UNKNOWN,
            "rereadAfterCondition",
            "state 9: acknowledgments",
        ),
        (
            &SHRINKS,
            "saturationCoveredInFlight",
            "state 10: write of request 4",
        ),
    ] {
        plant.set(true);
        let failed = failure(name, Driver::Faithful, |_| ());
        plant.set(false);
        assert_eq!(failed, error, "{name}");
    }
}

/// A trace's name, the disagreement that an edit to one recorded state leads to, and the edit.
type Altered = (&'static str, &'static str, fn(&mut Value));

#[track_caller]
fn each_fails(rows: &[Altered]) {
    for (name, error, edit) in rows {
        assert_eq!(failure(name, Driver::Faithful, edit), *error, "{name}");
    }
}

/// Each edit to one compared variable of a recorded state, made alone, fails its trace on the component the row names:
/// at the state it changes, or for a request's basis and value at the step that sends the request.
#[test]
fn an_altered_coverage_trace_fails_at_the_state_it_changes() {
    const REFUSES: &str = "successorRefusesAckedFill";
    each_fails(&[
        (REFUSES, "state 2: page 0", |trace| {
            of(var(trace, 2, "pages"), 0)["fence"] = int(2);
        }),
        (REFUSES, "state 2: page 0", |trace| {
            of(var(trace, 2, "pages"), 0)["ver"] = int(2);
        }),
        (REFUSES, "state 8: page 0", |trace| {
            of(var(trace, 8, "pages"), 0)["entries"] = empty();
        }),
        (REFUSES, "state 8: page 0", |trace| {
            of(var(trace, 8, "pages"), 0)["sat"] = true.into();
        }),
        (REFUSES, "state 2: commits of page 0", |trace| {
            of(var(trace, 2, "results"), 0)["ok"] = false.into();
        }),
        (REFUSES, "state 3: fenced pages of tenure 1", |trace| {
            *of(var(trace, 3, "fenced"), 0) = empty();
        }),
        (REFUSES, "state 3: known pages of tenure 1", |trace| {
            of(of(var(trace, 3, "known"), 0), 0)["ver"] = int(2);
        }),
        (REFUSES, "state 7: covered set of tenure 1", |trace| {
            of(var(trace, 7, "cov"), 0)["entries"] = empty();
        }),
        (REFUSES, "state 12: covered set of tenure 2", |trace| {
            of(var(trace, 12, "cov"), 1)["entries"] = empty();
        }),
        (
            "successorRefusesAckedFillsOnBothPages",
            "state 10: saturated pages of tenure 1",
            |trace| {
                of(var(trace, 10, "cov"), 0)["sat"]["#set"] = serde_json::json!([int(1)]);
            },
        ),
        (REFUSES, "state 7: entries of tenure 1", |trace| {
            let entries = &mut of(var(trace, 7, "cov"), 0)["entries"]["#set"];
            entries.as_array_mut().unwrap().push(tuple(1, 2));
        }),
        (
            "newerFenceWithdraws",
            "state 4: withdrawal of tenure 1",
            |trace| *var(trace, 4, "withdrawn") = empty(),
        ),
        (
            "successorAdmitsUncoveredKey",
            "state 7: admitted fill",
            |trace| *var(trace, 7, "resident") = empty(),
        ),
        (REFUSES, "state 16: refused fills", |trace| {
            *var(trace, 16, "refused") = empty();
        }),
        (REFUSES, "state 9: acknowledgments", |trace| {
            var(trace, 9, "acks")["#set"][0]["id"] = int(2);
        }),
        ("confirmAfterFenceTimeout", "state 6: adoptions", |trace| {
            var(trace, 6, "adoptions")["#set"][0]["basis"] = int(1)
        }),
        (REFUSES, "state 7: requests in flight", |trace| {
            var(trace, 7, "inflight")["#set"][0]["page"] = int(1);
        }),
        (REFUSES, "state 8: write of request 3", |trace| {
            var(trace, 7, "inflight")["#set"][0]["at"] = int(2);
        }),
        (REFUSES, "state 8: write of request 3", |trace| {
            var(trace, 7, "inflight")["#set"][0]["value"]["entries"] = empty();
        }),
        (REFUSES, "state 8: requests awaiting a reply", |trace| {
            *var(trace, 8, "pending") = empty();
        }),
        (REFUSES, "state 9: count of requests", |trace| {
            *var(trace, 9, "nextId") = int(5);
        }),
        (
            "coverLosesToSuccessorFence",
            "state 15: re-reads behind a failed condition",
            |trace| *var(trace, 15, "stale") = empty(),
        ),
        (
            "saturateAfterReject",
            "state 9: re-reads behind a size rejection",
            |trace| *var(trace, 9, "oversized") = empty(),
        ),
    ]);
}

/// The states inside a fence call of tenure 2 are compared in their places, for the store, for tenure 1 and for tenure 2
/// as it was read ahead of the call: behind the call's read, behind its write, and behind each step that tenure 1 takes
/// there.
#[test]
fn an_altered_state_inside_a_fence_call_fails_at_that_state() {
    each_fails(&[
        ("fenceLosesRace", "state 8: requests in flight", |trace| {
            *var(trace, 8, "inflight") = empty()
        }),
        ("fenceLosesRace", "state 9: page 0", |trace| {
            of(var(trace, 9, "pages"), 0)["fence"] = int(2);
        }),
        ("fenceLosesRace", "state 10: acknowledgments", |trace| {
            *var(trace, 10, "acks") = empty();
        }),
        ("successorFenceBeforeCover", "state 9: page 0", |trace| {
            of(var(trace, 9, "pages"), 0)["fence"] = int(1)
        }),
        (
            "successorFenceBeforeCover",
            "state 10: known pages of tenure 2",
            |trace| of(of(var(trace, 10, "known"), 1), 0)["ver"] = int(1),
        ),
        (
            "successorFenceBeforeCover",
            "state 12: covered set of tenure 1",
            |trace| of(var(trace, 12, "cov"), 0)["entries"] = empty(),
        ),
        (
            "successorFenceBeforeCover",
            "state 12: cover end Err(NewerFence { page: 0, fence: 12884901892 })",
            |trace| *var(trace, 12, "withdrawn") = empty(),
        ),
    ]);
}

/// At a ruled difference the client is held to the model's set less the ruled pair: a model state without the pair fails
/// there, and so does one with another. The request that `saturationCoveredInFlight` leaves in flight is held to its
/// value behind the last state.
#[test]
fn a_ruled_difference_that_does_not_show_fails_at_its_state() {
    each_fails(&[
        (
            "rereadAfterCondition",
            "state 9: re-reads behind a failed condition",
            |trace| *var(trace, 9, "stale") = empty(),
        ),
        (
            "saturateAfterReject",
            "state 12: entries of tenure 1",
            |trace| of(var(trace, 12, "cov"), 0)["entries"]["#set"][0] = tuple(3, 1),
        ),
        (
            "saturationCoveredInFlight",
            "state 10: entries of tenure 1",
            |trace| of(var(trace, 10, "cov"), 0)["entries"] = empty(),
        ),
        (
            "saturationCoveredInFlight",
            "state 10: write of request 4",
            |trace| var(trace, 10, "inflight")["#set"][0]["value"]["sat"] = false.into(),
        ),
    ]);
}

/// A trace of another model text, one whose step count is not its recipe's length or whose states are not one more, and
/// one that records another action than its recipe's are refused by name ahead of the replay, also where an earlier
/// state disagrees. A recipe entry that names its recorded action with another page reaches the client and fails there.
#[test]
fn a_coverage_trace_of_another_model_text_step_count_or_recipe_is_refused() {
    each_fails(&[
        ("newerFenceWithdraws", "fixture model digest", |trace| {
            trace["#meta"]["coverage"]["model_sha256"] = "stale".into();
        }),
        ("newerFenceWithdraws", "fixture steps", |trace| {
            trace["states"].as_array_mut().unwrap().pop();
        }),
        ("newerFenceWithdraws", "fixture steps", |trace| {
            trace["#meta"]["coverage"]["steps"] = 3.into();
        }),
        ("newerFenceWithdraws", "state 4: recipe", |trace| {
            *var(trace, 1, "pages") = Value::Null;
            trace["#meta"]["coverage"]["recipe"][3] = "reread(1, 0)".into();
        }),
        ("newerFenceWithdraws", "state 4: recipe", |trace| {
            trace["#meta"]["coverage"]["recipe"][3] = "fence(3, 0)".into();
        }),
        ("newerFenceWithdraws", "state 2: recipe", |trace| {
            trace["states"][2]["mbt::actionTaken"] = "rejectId".into();
        }),
        (
            "newerFenceWithdraws",
            "state 1: requests in flight",
            |trace| {
                trace["#meta"]["coverage"]["recipe"][0] = "fence(2, 1)".into();
            },
        ),
    ]);
}

/// Quint makes each recipe's trace again; the committed fixture must equal it byte for byte, so the workspace replay
/// of the committed fixtures replays the model's traces.
#[test]
#[ignore = "generated coverage traces; the quint lane runs it with Quint on PATH"]
fn generated_coverage_traces_replay() {
    use crate::bind::fixture::ReplayScratch;

    let traces = ReplayScratch::tool("coverage", "coverage_fixtures", &[]);
    let mut steps = 0;
    for (name, committed, _) in RUNS {
        let generated = traces.trace(name);
        assert!(
            generated == committed,
            "{name}: the committed trace differs from the model's"
        );
        let taken = replay(name, &generated, Driver::Faithful);
        steps += taken
            .unwrap_or_else(|error| panic!("{name}: {error}"))
            .len();
    }
    println!(
        "core replay: traces={} actions={steps} agreement=all",
        RUNS.len()
    );
}
