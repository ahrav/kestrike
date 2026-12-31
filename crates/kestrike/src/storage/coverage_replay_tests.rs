//! Replays the coverage model's committed traces against the coverage client, the [`Fencing`] of two tenures over one
//! store.
//!
//! Each trace under `coverage_replay_fixtures` is one run of the coverage family, its recipe as the unchanged
//! `quint/coverage.qnt` takes it from a start with every page unfenced: seventeen traces of 249 steps. The replay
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
//! | `hold(t, k, v, full)` | [`Fencing::hold`] |
//! | `cover(t, p, full)` | [`Fencing::cover_begin`] of the entries held on the page, which returns the page request |
//! | a cover's `apply` or `reject` | [`PageRequest::run`] |
//! | a cover's `reply` or `timeout` | [`Fencing::cover_end`] of what the run returned |
//! | `reread(t, p)`, `saturate(r)` | the run of the re-read that `cover_end` returned, then `cover_end` |
//! | `fill(t, k, v)` | [`Fencing::admits`] |
//!
//! `full` is the model's choice to saturate the page. A trace states it, and no call takes it: the client judges the
//! page's size by itself.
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
//!   pages it covers whole, read through one further key a page, and its entries; its withdrawal, with the page and the
//!   newer fence it stands on; and the keys whose fill it admits, which are the uncovered ones once every page is
//!   fenced and none before that or behind a withdrawal. The entries are read for the model's three keys, and the
//!   covered keys and the fills for those keys at version 1.
//! - The decision at each `fill`, and the fills refused so far.
//! - What the calls returned: `Done` exactly where the model acknowledges a cover or adopts a fence, held under the
//!   entry and the id that the driver keeps for the call; the covers that wait for the store or for their reply, and
//!   the count of requests; and the re-reads behind a failed condition and behind a size rejection. A fence's request
//!   is the driver's own entry, to which the call's write holds the client.
//! - Each request as the store received it: a write's page, the version it conditions on and its value, and the page of
//!   the one read of a fence or a re-read. A request that a trace leaves in flight runs behind the last state for this
//!   comparison alone.
//!
//! The covers that wait and the count of requests are the driver's own books of what the calls returned: a cover's id,
//! tenure, page and the entry of its step at each state, and its basis and value once, as the store receives its write.
//! The count is of the writes asked for, one below the model's `nextId`, and leaves re-reads out. The request that a
//! fencing awaits and its own count of steps are read nowhere. Four numbers stand under an offset: a page starts
//! at version 1 where the model starts at 0, the store counts one commit more of a page than the model, the one that
//! created it, a fence is compared as its tenure's place among the sessions, and an unfenced page has no known value
//! where the model holds the empty page. A tenure's mark for a re-read is compared while the tenure is live, since the
//! model leaves it standing behind a withdrawal, where no action reads it; [`LEFT`] names each state where one stands.
//!
//! On these traces the model and the client differ at two places, which [`RULED`] names; the replay holds the client
//! to the model's set less the pairs named there for the state. The model marks a page for a re-read at a coverage write's
//! timeout, where the client answers [`Cover::Unresolved`], keeps its basis and re-reads behind a failed condition or
//! a size rejection alone. The model keeps a page's entries in a tenure's coverage beside the page's saturation, where
//! the client removes them; the covered keys and the saturated pages agree there.
//!
//! # What is not compared or reached
//!
//! `resident` is read at a `fill` alone, since the client keeps no resident set: the eviction at an `invalidate` is
//! the owner's and has no tie to code here. The client holds no kind of a fence request, so a first fence and a
//! confirming one are compared as one kind, and the `k` and `v` of a fence request, 0 in the model, not at all.
//! `succeeded`, `timedOut`, `prevCov` and `turn` are compared nowhere, and `results` through the commits alone.
//!
//! No trace takes a re-read behind a timeout; a `timeout` ahead of the store's application or behind a write that
//! failed its condition; a `reject` whose reply is lost or whose request stands over an earlier version than the
//! page's; a re-read behind a size rejection that finds a newer fence; an accepted re-read of a pair that its tenure
//! does not cover already, which the model has none of; an INVALIDATE of tenure 2, of a tenure with a page unfenced or
//! on a page the tenure knows saturated, or of one whose client waits with a re-read, where the model keeps the stale
//! mark or rejected cover and the client, when issuing a write for an INVALIDATE of the re-read's page, replaces the
//! request it awaits; or a fence of a page the store holds saturated. No trace holds a fence step inside another fence
//! call, which the driver refuses also where that fence would end at its read, or two covers of one tenure in flight,
//! where the model and the client each await a reply for each page, or a second entry on a page behind an unknown
//! outcome, where the client saturates the page in memory and the model does not. [`Fencing::fence_all`], which reads
//! the pages still unfenced, unless already withdrawn, in whole admitted groups until a result check withdraws, ahead
//! of its first write, is not driven. The model has no recovery step, so no trace reaches a warm load. No trace takes a
//! `repeat` or an `answer`.

macro_rules! unit_test {
    ($($test:tt)*) => { $crate::library_unit_test! { $($test)* } };
}

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::RangeInclusive;
use std::rc::Rc;
use std::sync::LazyLock;

use serde_json::Value;
use sha2::{Digest, Sha256};

use super::capture_replay_tests::{empty, int, parsed};
use super::keyops_replay_tests::altered;
use super::page_coverage::{
    ACK_ON_UNKNOWN, Cover, Fencing, Interval, PageReply, PageRequest, Progress, SHRINKS, Withdraw,
    decode_entries, encode_entries, page_len,
};
use super::store::sim::{Arm, MemLog, Recorder, Request, Shared};
use super::store::{Client, Item, Key, Outcome, Store, Unavailable, Version, Write};
use super::store_tests::{client, record, shard};
use super::{CacheVersion, session_at};
use crate::failover::records::{CoveragePage, Namespace, Record, ShardRecord};
use crate::net::ownership::{Shard, ShardGeneration};
use crate::replay_trace;

macro_rules! runs {
    ($($name:literal: $steps:literal, $recipe:literal;)*) => {
        [$((
            $name,
            include_str!(concat!("coverage_replay_fixtures/", $name, ".itf.json")),
            $steps,
            $recipe,
        )),*]
    };
}

/// Each run's name, its committed trace, its steps and the SHA-256 of its recipe, the compact JSON text of the array
/// under `#meta`. A pin changes by hand, with the family's registered recipe.
static RUNS: [(&str, &str, usize, &str); 17] = runs![
    "successorRefusesAckedFill": 16, "669796b777e4f1dd4a924dab460d4067e505d3a4ff88f594d4785fea84da08d6";
    "successorRefusesAckedFillsOnBothPages": 20, "d17bf1b25463f194abbff6a0506d54ef0eeb5ffaa59985014f92c6f829765c8c";
    "coverLosesToSuccessorFence": 16, "bc1e9ba406a807c74d5ceda85f1dba641faacb3efd9f4d3c03fb2cf7e0c298ba";
    "confirmAfterFenceTimeout": 6, "b550a1777b735e07a0746565c0f9b60100727a0ad63e8fd00079f3294cb89953";
    "newerFenceWithdraws": 4, "6792d2cd44277659e361435dd6b18a59c3a1e2f8f922d0f313dada16de099b35";
    "saturationCoveredInFlight": 10, "aa8590c4cb189ee00b902bd94862253595668b1e0a846eeed9b4a7e33d15e7c3";
    "ackBeforeSuccessorFence": 12, "2aa366d49f240cbebd0f91b02cc944879dcebd25aeb03e064e441937a2f512f4";
    "successorFenceBeforeCover": 13, "2ae0870a48702615e423dd9269671829ace36b541bbb4ef994ecbc84d2e9b556";
    "rereadAfterCondition": 16, "805c45c773756c90da6d1fa7b5c4d8f5b61ce48e598e3fcc43b05b79c311c2d6";
    "saturateAfterReject": 12, "9d69cd779a5c6a437a98ca006a63bae66f14e29bb1f0a59341dd275dd8b7d005";
    "carryAfterConfirm": 19, "4595ff082024200720a2d7a35d798d1bcc0dfb0fae20c5281410db5db1275c62";
    "fenceLosesRace": 19, "f7ef607c42d49b78c9c89c1fc5078dbc15b19edbb338fa4df9bc37c4bdb784cc";
    "successorRefusesFillOfAckedResident": 17, "fad16c6d942bc22c435c23278b4029fcdf624122796d4e82600cad4c9dd2102d";
    "successorAdmitsUncoveredKey": 18, "5708dceec706dab39697101d25877d7f3316be0f5b267c6aa33cb68130d40322";
    "fencedBeforeFirstFill": 17, "ca7efdddaee8f9d8a39f16579407a98a501135bc7260c589b205f891fdf99481";
    "heldEntriesShareOneWrite": 20, "f5795133613bf4cdb99c908c9dbb358471c546db753ebb08ece0fba9dcc11ecc";
    "heldBesideAWriteLeavesWithTheNext": 14, "30db15573d8084677a026ba0d91b2c22f323cd4f7ef645db4018d22afa01787a";
];
/// The steps of the committed traces that take each action but `repeat` and `answer`, counting the step alternatives
/// plus `submit` and `withdraw`: eleven of the thirteen alternatives of the model's `step`, and those two, which run
/// inside others.
const TAKEN: [(&str, usize); 13] = [
    ("applyId", 74),
    ("cover", 3),
    ("fence", 56),
    ("fill", 15),
    ("hold", 4),
    ("invalidate", 17),
    ("rejectId", 1),
    ("replyId", 72),
    ("reread", 3),
    ("saturateId", 1),
    ("submit", 76),
    ("timeoutId", 3),
    ("withdraw", 3),
];
/// The model's `step`. It has thirteen alternatives, and [`TAKEN`] counts eleven of them: all but `repeat` and
/// `answer`, which no committed trace takes.
const STEP: &str = "  action step = any {
    nondet t = tenures.oneOf()
    nondet p = PAGES.oneOf()
    any { fence(t, p), reread(t, p) },
    nondet t = tenures.oneOf()
    nondet k = KEYS.oneOf()
    nondet v = VERSIONS.oneOf()
    any { invalidate(t, k, v), fill(t, k, v), repeat(t, k, v), answer(t, k, v) },
    nondet t = tenures.oneOf()
    nondet k = KEYS.oneOf()
    nondet v = VERSIONS.oneOf()
    nondet full = Set(true, false).oneOf()
    hold(t, k, v, full),
    nondet t = tenures.oneOf()
    nondet p = PAGES.oneOf()
    nondet full = Set(true, false).oneOf()
    cover(t, p, full),
    nondet i = 1.to(REQUESTS).oneOf()
    any { applyId(i), rejectId(i), replyId(i), timeoutId(i), saturateId(i) },
  }";
/// Model text pinned for the definitions that [`Replay::tenured`] transcribes, since no variable of a state holds them:
/// the pairs that a coverage covers, and the admission decision of a `fill` rather than its full guard. No trace takes
/// a `fill` that the guard disables, so a model with another guard gives these traces as well.
const TRANSCRIBED: [&str; 6] = [
    "  pure def covered(c: Cov, k: int, v: int): bool = c.entries.contains((k, v)) or c.sat.contains(pageOf(k))\n",
    "  def live(t: int): bool = tenures.contains(t) and not(withdrawn.contains(t))\n",
    "    val ready = fenced.get(t) == PAGES\n",
    "      live(t), ready, not(resident.contains((t, k, v))), not(refused.contains((t, k, v))), tick,\n",
    "      if (covered(cov.get(t), k, v)) all { refused' = refused.union(Set((t, k, v))), resident' = resident }\n",
    "      else all { resident' = resident.union(Set((t, k, v))), refused' = refused },\n",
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
const RULED: [Ruled; 7] = [
    ("rereadAfterCondition", 9..=11, REREADS, (1, 0)),
    ("saturateAfterReject", 10..=12, ENTRIES, (1, 1)),
    ("saturationCoveredInFlight", 10..=10, ENTRIES, (1, 1)),
    ("heldEntriesShareOneWrite", 9..=20, ENTRIES, (1, 1)),
    ("heldEntriesShareOneWrite", 9..=20, ENTRIES, (3, 1)),
    ("heldBesideAWriteLeavesWithTheNext", 9..=14, ENTRIES, (1, 1)),
    ("heldBesideAWriteLeavesWithTheNext", 9..=14, ENTRIES, (3, 1)),
];
const REREADS: &str = "re-reads behind a failed condition";
const ENTRIES: &str = "entries of tenure 1";
/// The places where the model leaves a stale mark, tenure 1's of page 0, behind the tenure's withdrawal. No action
/// reads it there and the client keeps no re-read.
const LEFT: [(&str, RangeInclusive<usize>); 2] = [
    ("coverLosesToSuccessorFence", 16..=16),
    ("successorFenceBeforeCover", 12..=13),
];
const MODEL: &[u8] = include_bytes!("../../../../quint/coverage.qnt");
const PAGES: u16 = 2;
const KEYS: RangeInclusive<i64> = 1..=3;
/// The intervals of one key that a page may hold; no trace gives a key a second one.
const INTERVALS: usize = 4;
/// The fence that stands for each of the model's: none, and the session of each tenure.
static FENCES: LazyLock<[u64; 3]> = LazyLock::new(|| [0, session(1).get(), session(2).get()]);

/// How the replay drives the client: as the table of the module doc says, or with the one departure of a control. An
/// `invalidate`, a `reread` or a `saturate` step makes no call, or a tenure's admissible fills are asked of its
/// coverage without the fencing's gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Driver {
    Faithful,
    CoverDropped,
    HeldWriteDropped,
    RereadDropped,
    SaturationDropped,
    GateDropped,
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
    /// The model's value for `value` at `version`. A fence or a key that the model has no value for reads -1, which no
    /// state of the model holds, and so does the version of an interval of more than one.
    fn of(value: &CoveragePage, version: Version) -> Self {
        let fence = FENCES.iter().position(|fence| *fence == value.fence);
        let entries = decode_entries(&value.entries);
        let entries = entries.map(|held| pairs(held.iter().map(|(key, at)| pair(key, *at))));
        Self {
            fence: fence.map_or(-1, |place| place as i64),
            ver: version.get() as i64 - 1,
            entries: entries.unwrap_or_else(|| BTreeSet::from([(-1, -1)])),
            sat: value.saturated,
        }
    }
}

/// The set of the pairs `held`, with (-1, -1) in it where `held` gives a pair twice, which no model state does.
fn pairs(held: impl Iterator<Item = (i64, i64)>) -> BTreeSet<(i64, i64)> {
    let mut set = BTreeSet::new();
    for pair in held {
        if !set.insert(pair) {
            set.insert((-1, -1));
        }
    }
    set
}

/// The model's pair for the versions `at` of `key`.
fn pair(key: &[u8; 32], at: Interval) -> (i64, i64) {
    let k = KEYS.into_iter().find(|k| object(*k) == *key);
    let v = (at.low() == at.high()).then_some(at.low().0 as i64);
    (k.unwrap_or(-1), v.unwrap_or(-1))
}

/// The page of the model's key `k`.
fn page_of(k: i64) -> i64 {
    (k - 1) % i64::from(PAGES)
}

/// The key that the model's key `k` stands for, on page [`page_of`] `k`.
fn object(k: i64) -> [u8; 32] {
    let nth = (k - 1) / i64::from(PAGES);
    super::page_coverage::key_on(page_of(k) as u16, record().pages, nth as usize)
}

fn entry((k, v): (i64, i64)) -> ([u8; 32], Interval) {
    let version = CacheVersion(v as u64);
    (object(k), Interval::new(version, version).unwrap())
}

/// A key of page `p` that no step names, so a coverage covers it exactly where it holds the page saturated.
fn further(p: u16) -> [u8; 32] {
    object(5 - i64::from(p))
}

/// The session of tenure `t`, which the model counts from 1.
fn session(t: i64) -> super::Session {
    session_at(record().generation.get(), t as u32 - 1)
}

#[derive(Debug, serde::Deserialize)]
struct Cov {
    entries: BTreeSet<(i64, i64)>,
    sat: BTreeSet<i64>,
}

#[derive(Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Fence,
    Confirm,
    Cover,
}

#[derive(Debug, serde::Deserialize)]
struct Req {
    id: i64,
    t: i64,
    kind: Kind,
    page: i64,
    at: i64,
    value: Page,
    k: i64,
    v: i64,
}

/// A request's id, its tenure, its page and, for a cover, its entry.
type Listed = (i64, i64, i64, Option<(i64, i64)>);

impl Req {
    fn listed(&self) -> Listed {
        let entry = (self.kind == Kind::Cover).then_some((self.k, self.v));
        (self.id, self.t, self.page, entry)
    }
}

#[derive(Debug, serde::Deserialize)]
struct Decided {
    ok: bool,
    p: i64,
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, serde::Deserialize)]
struct Ack {
    t: i64,
    k: i64,
    v: i64,
    id: i64,
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, serde::Deserialize)]
struct Adoption {
    t: i64,
    p: i64,
    basis: i64,
}

/// The variables of a model state that the replay reads.
#[derive(Debug, serde::Deserialize)]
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
    /// The model state `state`, or the variable that is missing or whose keys are not the model's pages and tenures. A
    /// variable outside its type fails the state without its name.
    fn read(state: &Value) -> Result<Self, String> {
        let own = |(name, value): (&String, &Value)| {
            let name = name.strip_prefix("coverageCase::coverage::")?;
            Some((name.to_owned(), value.clone()))
        };
        let variables = state.as_object().ok_or("model state")?.iter();
        let variables: serde_json::Map<_, _> = variables.filter_map(own).collect();
        let read: Self = serde_json::from_value(variables.into())
            .map_err(|error| format!("model state: {error}"))?;
        let paged = |map: &BTreeMap<i64, Page>| map.keys().copied().eq(0..PAGES.into());
        let known = read.known.values().all(paged);
        for (variable, whole) in [
            ("pages", paged(&read.pages)),
            ("fenced", read.fenced.keys().eq(&[1, 2])),
            ("cov", read.cov.keys().eq(&[1, 2])),
            ("known", known && read.known.keys().eq(&[1, 2])),
            (
                "withdrawn",
                read.withdrawn.iter().all(|t| [1, 2].contains(t)),
            ),
        ] {
            if !whole {
                return Err(format!("keys of {variable}"));
            }
        }
        Ok(read)
    }
}

/// One step of a recipe. A request goes by the model's id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Fence { t: i64, p: u16 },
    Invalidate { t: i64, k: i64, v: i64 },
    Hold { t: i64, k: i64, v: i64 },
    Cover { t: i64, p: u16 },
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
        let arguments = arguments.split(", ").map(|argument| match argument {
            "true" => Ok(1),
            "false" => Ok(0),
            number => number.parse(),
        });
        let arguments: Vec<i64> = arguments.collect::<Result<_, _>>().ok()?;
        Some(match (action, &arguments[..]) {
            ("fence", &[t @ 1..=2, p @ 0..=1]) => Self::Fence { t, p: p as u16 },
            ("reread", &[t @ 1..=2, p @ 0..=1]) => Self::Reread { t, p: p as u16 },
            ("invalidate", &[t @ 1..=2, k @ 1..=3, v @ 1]) => Self::Invalidate { t, k, v },
            ("hold", &[t @ 1..=2, k @ 1..=3, v @ 1, 0..=1]) => Self::Hold { t, k, v },
            ("cover", &[t @ 1..=2, p @ 0..=1, 0..=1]) => Self::Cover { t, p: p as u16 },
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

    fn request_us(&self) -> Option<u64> {
        self.store.request_us()
    }
}

/// One tenure: its fencing, its client and the place where its store finds the replay.
struct Tenure {
    fencing: Fencing,
    client: Client<Interleaving, MemLog>,
    inside: Rc<RefCell<Option<Replay>>>,
}

/// What a tenure's fencing shows of itself.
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

    fn seen(&mut self, driver: Driver) -> Seen {
        let coverage = self.fencing.partial();
        let covers = |key: [u8; 32]| coverage.covers(&key, CacheVersion(1));
        let admits = |k: &i64| match driver {
            Driver::GateDropped => !covers(object(*k)),
            _ => self.fencing.admits(&object(*k), CacheVersion(1)),
        };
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
            entries: pairs(KEYS.flat_map(held)),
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

    /// The request as the model lists it.
    fn listed(&self, id: i64) -> Listed {
        let entry = match self.call {
            Call::CoverAsks(entry, _) | Call::CoverDecided(entry, _) => Some(entry),
            Call::FenceAsks | Call::FenceDecided => None,
        };
        (id, self.t, i64::from(self.page), entry)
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
    /// The model's actions of each step whose state was reached and agreed.
    taken: Vec<String>,
    store: Shared,
    /// The requests that the two tenures' clients sent since the driver last took them.
    requests: Recorder,
    /// The tenures, without the one whose fence call is on its way.
    tenures: [Option<Tenure>; 2],
    /// Each tenure as the last comparison ahead of its fence call read it, and as the present one reads it otherwise.
    seen: [Seen; 2],
    /// What each tenure's fencing answers to a fence past the last page: [`Withdraw::NoPage`] while it is live, and
    /// then the newer fence that the trace withdraws it on.
    latched: [Withdraw; 2],
    /// The writes asked for so far, which the model numbers from 1.
    issued: i64,
    held: BTreeMap<i64, Held>,
    /// The re-reads that wait to run, each under the id of the cover it follows.
    again: BTreeMap<i64, Again>,
    entries: BTreeSet<(i64, i64, i64)>,
    refused: BTreeSet<(i64, i64, i64)>,
    acks: BTreeSet<Ack>,
    adoptions: BTreeSet<Adoption>,
    /// The first failure inside the fence call on its way.
    failed: Option<String>,
}

impl Replay {
    /// The driver of `trace` over `store`, which holds the shard of `record` as it was created. The sessions, the pages
    /// and the keys here are those of [`world`], so another record is refused ahead of any request. Both fencings are
    /// new: a driver that takes over one that stands is left to the replay that first needs it. The store of a replay
    /// that fails is dropped: it stands, with its arms, where the replay stopped.
    fn new(
        name: &str,
        trace: &Value,
        driver: Driver,
        (store, record): (&Shared, &ShardRecord),
    ) -> Result<Self, String> {
        if *record != world() {
            return Err("a shard record of another world".into());
        }
        let steps = steps(trace)?;
        let states = trace["states"].as_array().unwrap().iter().enumerate();
        let states = states
            .map(|(i, state)| State::read(state).map_err(|error| format!("state {i}: {error}")));
        let requests = Recorder::new(store);
        let mut tenures = [1, 2].map(|t| Tenure::new(t, record, &requests));
        Ok(Self {
            name: name.into(),
            driver,
            states: states.collect::<Result<_, _>>()?,
            steps,
            at: 0,
            taken: Vec::new(),
            store: store.clone(),
            requests,
            seen: tenures.each_mut().map(|tenure| tenure.seen(driver)),
            latched: [Withdraw::NoPage { page: PAGES }; 2],
            tenures: tenures.map(Some),
            issued: 0,
            held: BTreeMap::new(),
            again: BTreeMap::new(),
            entries: BTreeSet::new(),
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

    /// Moves to the state the last step led to, compares the world with it and counts the step's action, with the
    /// actions that the model runs inside it.
    fn reach(&mut self) -> Result<(), String> {
        let inside = [("submit", self.submits()), ("withdraw", self.withdraws())];
        self.at += 1;
        self.agree()?;
        let inside = inside.into_iter().filter(|(_, runs)| *runs);
        self.taken.extend(inside.map(|(action, _)| action.into()));
        let (action, _) = &mut self.steps[self.at - 1];
        self.taken.push(std::mem::take(action));
        Ok(())
    }

    /// Takes the steps up to state `until`, or to the last one. A trace may not end inside a fence call, which brings
    /// its reply.
    fn through(mut self, until: usize) -> Result<Self, String> {
        while let Some(step) = self.next().filter(|_| self.at < until) {
            self = match step {
                Step::Fence { t, p } => self.fence(t, p)?,
                step => {
                    self.take(step)?;
                    self
                }
            };
        }
        Ok(self)
    }

    /// Runs the requests that the trace leaves with the store.
    fn rest(&mut self) -> Result<(), String> {
        let waiting = self.held.iter().filter(|(_, held)| held.waits());
        for id in waiting.map(|(id, _)| *id).collect::<Vec<_>>() {
            let run = self.run(id, None);
            run.map_err(|error| format!("state {}: {error}", self.at))?;
        }
        Ok(())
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

    /// The withdrawal of a tenure that reads page `page` at the state reached.
    fn newer(&self, page: u16) -> Withdraw {
        let fence = self.states[self.at].pages[&i64::from(page)].fence;
        let fence = FENCES[usize::try_from(fence).unwrap()];
        Withdraw::NewerFence { page, fence }
    }

    /// Holds `request`, the write of a cover of `entry`, under the model's next id.
    fn hold(&mut self, t: i64, entry: (i64, i64), request: PageRequest) {
        self.issued += 1;
        let page = request.page();
        let call = Call::CoverAsks(entry, request);
        self.held.insert(self.issued, Held { t, page, call });
    }

    fn cover(&mut self, t: i64, named: (i64, i64), carried: &[(i64, i64)]) -> Result<(), String> {
        let carried: Vec<_> = carried.iter().copied().map(entry).collect();
        match self.tenure(t)?.fencing.cover_begin(&carried) {
            Ok(Some(request)) => self.hold(t, named, request),
            refused => return Err(format!("cover begin {refused:?}")),
        }
        Ok(())
    }

    fn act(&mut self, step: Step) -> Result<(), String> {
        match step {
            Step::Fence { .. } => Err("a fence inside a fence call".into()),
            Step::Invalidate { .. } | Step::Hold { .. } if self.driver == Driver::CoverDropped => {
                Ok(())
            }
            Step::Cover { .. } if self.driver == Driver::HeldWriteDropped => Ok(()),
            Step::Invalidate { t, k, v } => self.cover(t, (k, v), &[(k, v)]),
            Step::Hold { t, k, v } => {
                self.tenure(t)?.fencing.hold(entry((k, v)));
                self.entries.insert((t, k, v));
                Ok(())
            }
            Step::Cover { t, p } => {
                let known = self.tenure(t)?.fencing.known(p);
                let known = known.map(|read| Page::of(read.value(), read.version()));
                let known = known.ok_or("a cover of an unfenced page")?;
                let owed = |(of, k, v): &(i64, i64, i64)| {
                    let here = *of == t && page_of(*k) == i64::from(p);
                    (here && !known.sat && !known.entries.contains(&(*k, *v))).then_some((*k, *v))
                };
                let owed: Vec<_> = self.entries.iter().filter_map(owed).collect();
                self.cover(t, (0, 0), &owed)
            }
            Step::Fill { t, k, v } => {
                let fill = (t, k, v);
                let fencing = &self.tenure(t)?.fencing;
                let admits = fencing.admits(&object(k), CacheVersion(v as u64));
                if !admits {
                    self.refused.insert(fill);
                }
                let agrees = self.states[self.at + 1].resident.contains(&fill) == admits;
                agrees.then_some(()).ok_or_else(|| "admitted fill".into())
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
                let waits = again.find(|(_, again)| {
                    !again.rejected && (again.t, again.request.page()) == (t, p)
                });
                self.reread(step, waits.map(|(id, _)| *id))
            }
            Step::Saturate(_) if self.driver == Driver::SaturationDropped => Ok(()),
            Step::Saturate(id) => {
                let waits = self.again.get(&id).filter(|again| again.rejected);
                self.reread(step, waits.map(|_| id))
            }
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

    /// Holds what the clients sent since the last look to one read of page `page`.
    fn read(&self, page: u16) -> Result<(), String> {
        let read = self.requests.take() == [Request::Read(Key::Page(shard(), page))];
        read.then_some(()).ok_or(format!("read of page {page}"))
    }

    /// Holds what the clients sent since the last look to one write, that of request `id` as the state reached holds
    /// it in flight: its page, the version it conditions on and its value.
    fn wrote(&self, id: i64) -> Result<(), String> {
        let mut in_flight = self.states[self.at].inflight.iter();
        let asked = in_flight.find(|req| req.id == id);
        let agrees = match (asked, &self.requests.take()[..]) {
            (Some(asked), [Request::Write(key, Write::Exact { expect, value })]) => {
                let value = CoveragePage::decode(value).unwrap();
                *key == Key::Page(shard(), asked.page as u16)
                    && expect.get() as i64 - 1 == asked.at
                    && Page::of(&value, expect.next().unwrap()) == asked.value
            }
            _ => false,
        };
        agrees.then_some(()).ok_or(format!("write of request {id}"))
    }

    /// Hands `reply` to the fencing for the cover `id` of tenure `t` and entry `(k, v)`, and keeps what the call
    /// returned: an acknowledgment, the cover's next write or its re-read. An ended cover answers a lost reply
    /// [`Cover::Unresolved`], an accepted re-read behind a failed condition [`Cover::Rebased`] and one behind a size
    /// rejection the saturated write, and a withdrawing step answers with the newer fence of the cover's page; every
    /// other answer is refused here, since the fencing keeps no trace of some.
    fn end(
        &mut self,
        step: Step,
        (t, id, (k, v)): (i64, i64, (i64, i64)),
        reply: PageReply,
    ) -> Result<(), String> {
        let withdraws = self.withdraws().then(|| self.newer(reply.page()));
        match self.tenure(t)?.fencing.cover_end(reply) {
            Ok(Cover::Done) => {
                let answered = (k > 0).then_some(Ack { t, k, v, id });
                self.acks.extend(answered);
            }
            Ok(Cover::Next(request)) => match rereads(&request) {
                Some(rejected) => {
                    let entry = (k, v);
                    let again = Again {
                        t,
                        entry,
                        rejected,
                        request,
                    };
                    self.again.insert(id, again);
                }
                None => self.hold(t, (k, v), request),
            },
            Ok(Cover::Unresolved) if matches!(step, Step::Timeout(_)) => {}
            Ok(Cover::Rebased) if matches!(step, Step::Reread { .. }) && withdraws.is_none() => {}
            Err(newer) if withdraws == Some(newer) => self.latched[t as usize - 1] = newer,
            answer => return Err(format!("cover end {answer:?}")),
        }
        Ok(())
    }

    /// Runs the re-read that follows cover `id` and hands its reply to the fencing.
    fn reread(&mut self, step: Step, id: Option<i64>) -> Result<(), String> {
        let waits = id.and_then(|id| Some((id, self.again.remove(&id)?)));
        let (id, again) = waits.ok_or("no re-read waits")?;
        let (t, page) = (again.t, again.request.page());
        let reply = again.request.run(&mut self.tenure(t)?.client);
        self.read(page)?;
        self.end(step, (t, id, again.entry), reply)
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
            (None, Err(newer)) if newer == replay.newer(page) => {
                replay.read(page).map_err(|error| replay.ahead(error))?;
                replay.latched[at] = newer;
            }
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
        self.read(page).map_err(|error| self.ahead(error))?;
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
        self.others(id)?;
        match self.next() {
            Some(Step::Reply(_) | Step::Timeout(_)) => Ok(()),
            _ => Err(self.ahead("a decided fence request without its reply")),
        }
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
                *seen = tenure.seen(self.driver);
            }
        }
        if !self.requests.take().is_empty() {
            return Err(format!("state {}: a request beside the calls", self.at));
        }
        let compared = self.stored().into_iter().chain(self.tenured());
        let mut compared = compared.chain(self.returned());
        match compared.find(|(_, agrees)| !agrees) {
            Some((component, _)) => Err(format!("state {}: {component}", self.at)),
            None => Ok(()),
        }
    }

    /// What the client's set `component` is held to where the model's reads `model`: the same set, less each pair that
    /// [`RULED`] names at the state reached, and no set where the model lacks one of those pairs. So a ruled difference
    /// that no longer shows fails, on either side.
    fn less_ruled(
        &self,
        component: &str,
        mut model: BTreeSet<(i64, i64)>,
    ) -> Option<BTreeSet<(i64, i64)>> {
        let here = |(name, states, of, _): &&Ruled| {
            *name == self.name && states.contains(&self.at) && *of == component
        };
        let mut ruled = RULED.iter().filter(here);
        ruled.all(|(.., pair)| model.remove(pair)).then_some(model)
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
            let commits = st.results.values().filter(|of| of.ok && of.p == at);
            let agrees = store.commit_count(&key) == commits.count() + 1;
            compared.push((format!("commits of page {p}"), agrees));
        }
        compared
    }

    /// What each tenure's fencing shows, in the form of [`Replay::stored`].
    fn tenured(&self) -> Vec<(String, bool)> {
        let st = &self.states[self.at];
        let mut compared = Vec::new();
        for ((t, seen), latched) in (1..).zip(&self.seen).zip(&self.latched) {
            let known = (0..).zip(&seen.known);
            let fenced = known.clone().filter(|(_, page)| page.is_some());
            let fenced: BTreeSet<i64> = fenced.map(|(p, _)| p).collect();
            let known: BTreeMap<i64, Page> = known
                .map(|(p, page)| (p, page.clone().unwrap_or_default()))
                .collect();
            let cov = &st.cov[&t];
            let blocks = |k: &i64| cov.entries.contains(&(*k, 1)) || cov.sat.contains(&page_of(*k));
            let covered: BTreeSet<_> = KEYS.filter(blocks).map(|k| (k, 1)).collect();
            let entries = self.less_ruled(&format!("entries of tenure {t}"), cov.entries.clone());
            let withdrawn = st.withdrawn.contains(&t);
            let withdraws = matches!(seen.latched, Withdraw::NewerFence { .. });
            let withdrawal = withdrawn == withdraws && seen.latched == *latched;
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
                ("entries", entries.as_ref() == Some(&seen.entries)),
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
        let asked =
            |requests: &[Req]| -> BTreeSet<Listed> { requests.iter().map(Req::listed).collect() };
        let pending = self.held.iter();
        let pending: BTreeMap<Listed, bool> = pending
            .map(|(id, held)| (held.listed(*id), held.waits()))
            .collect();
        let in_flight = pending.iter().filter(|(_, waits)| **waits);
        let again = |rejected: bool| {
            let again = self.again.iter();
            again.filter(move |(_, again)| again.rejected == rejected)
        };
        let page = |again: &Again| i64::from(again.request.page());
        let marks = again(false).map(|(_, again)| (again.t, page(again)));
        let oversized: BTreeSet<Listed> = again(true)
            .map(|(id, again)| (*id, again.t, page(again), Some(again.entry)))
            .collect();
        let withdrawn = |(t, _): &(i64, i64)| st.withdrawn.contains(t);
        let (behind, live): (BTreeSet<_>, _) = st.stale.iter().copied().partition(withdrawn);
        let live = self.less_ruled(REREADS, live) == Some(marks.collect());
        let mut left = LEFT.iter();
        let left = left.any(|(name, states)| *name == self.name && states.contains(&self.at));
        let left = behind == BTreeSet::from_iter(left.then_some((1, 0)));
        let in_flight = asked(&st.inflight).iter().eq(in_flight.map(|(req, _)| req));
        let pending = asked(&st.pending).iter().eq(pending.keys());
        let oversized = asked(&st.oversized) == oversized;
        let compared = [
            ("refused fills", st.refused == self.refused),
            ("acknowledgments", st.acks == self.acks),
            ("adoptions", st.adoptions == self.adoptions),
            ("requests in flight", in_flight),
            ("requests awaiting a reply", pending),
            ("count of requests", st.next_id == self.issued + 1),
            (REREADS, live),
            ("stale marks behind a withdrawal", left),
            ("re-reads behind a size rejection", oversized),
        ];
        compared.map(|(what, agrees)| (what.into(), agrees)).into()
    }
}

/// The record of the one world of the replay: a shard of two pages, each capped at one entry.
fn world() -> ShardRecord {
    ShardRecord {
        pages: PAGES.try_into().unwrap(),
        page_cap: u32::try_from(page_len(1)).unwrap().try_into().unwrap(),
        ..record()
    }
}

/// The driver of `trace`, that of run `name` or an altered copy of it, under `driver`, at the initial state and over a
/// store of its own.
fn opened(name: &str, trace: &Value, driver: Driver) -> Result<Replay, String> {
    let store = Shared::new();
    client(&store).create_shard(world()).unwrap();
    let mut replay = Replay::new(name, trace, driver, (&store, &world()))?;
    replay.agree()?;
    Ok(replay)
}

/// Drives `json` to its last state, where the store and the clients then stand, or names the first disagreement with
/// the index of its state.
fn driven(name: &str, json: &str, driver: Driver) -> Result<Replay, String> {
    opened(name, &parsed(json, "coverage", MODEL)?, driver)?.through(usize::MAX)
}

/// Drives `json` as [`driven`] does, once its recipe is the one that [`RUNS`] pins for run `name`, and runs the
/// requests that the trace leaves with the store. Returns the steps whose states agreed and the model's actions that
/// they took.
fn replay(name: &str, json: &str, driver: Driver) -> Result<(usize, Vec<String>), String> {
    let trace = parsed(json, "coverage", MODEL)?;
    let recipe = Sha256::digest(trace["#meta"]["coverage"]["recipe"].to_string());
    let recipe: String = recipe.iter().map(|byte| format!("{byte:02x}")).collect();
    let (.., pinned) = RUNS.iter().find(|(run, ..)| *run == name).unwrap();
    if recipe != *pinned {
        return Err("fixture recipe".into());
    }
    let mut replay = opened(name, &trace, driver)?.through(usize::MAX)?;
    replay.rest()?;
    Ok((replay.at, replay.taken))
}

/// Each committed trace agrees with the client and the store at its initial state and after each of its steps, as
/// [`RUNS`] counts them, but for the differences of [`RULED`], which show at each of their states. The traces take the
/// actions of the model as [`TAKEN`] counts them, and the model's text
/// holds each definition of [`TRANSCRIBED`].
#[test]
fn committed_coverage_traces_replay() {
    let mut taken = BTreeMap::new();
    for (name, json, steps, _) in RUNS {
        let replayed = replay(name, json, Driver::Faithful);
        let (reached, actions) = replayed.unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(reached, steps, "{name}");
        for action in actions {
            *taken.entry(action).or_insert(0) += 1;
        }
    }
    let taken: Vec<(&str, usize)> = taken.iter().map(|(a, n)| (a.as_str(), *n)).collect();
    assert_eq!(taken, TAKEN);
    let runs: BTreeSet<&str> = RUNS.iter().map(|(name, ..)| *name).collect();
    assert_eq!(runs.len(), RUNS.len(), "each run stands once");
    let model = std::str::from_utf8(MODEL).unwrap();
    assert_eq!(replay_trace::step_line(model, STEP), Ok(()));
    for definition in TRANSCRIBED {
        assert!(model.contains(definition), "{definition}");
    }
}

/// The committed trace of run `name` with `edit` applied to it.
fn edited(name: &str, edit: impl FnOnce(&mut Value)) -> String {
    let (_, json, ..) = RUNS.iter().find(|(run, ..)| *run == name).unwrap();
    altered(json, edit)
}

/// The disagreement of the trace of run `name`, with `edit` applied to it, under `driver`.
fn failure(name: &str, driver: Driver, edit: impl FnOnce(&mut Value)) -> String {
    replay(name, &edited(name, edit), driver).unwrap_err()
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

fn set(members: &[Value]) -> Value {
    serde_json::json!({ "#set": members })
}

/// The trace of each row, with the row's edit made alone, fails with the row's disagreement under `$driver`.
macro_rules! each_fails {
    ($driver:expr; $($name:expr, $error:expr, |$trace:ident| $edit:expr;)*) => {
        let rows: &[(&str, &str, fn(&mut Value))] = &[$(($name, $error, |$trace| { $edit; })),*];
        for (name, error, edit) in rows {
            assert_eq!(failure(name, $driver, edit), *error, "{name}");
        }
    };
}

/// A text of the model whose `step` holds one more choice is refused, also beside the committed declaration in a
/// comment.
#[test]
fn negative_control_a_coverage_model_whose_step_holds_one_more_choice_is_refused() {
    replay_trace::refuses_a_grown_step(MODEL, STEP);
}

/// A driver that makes no call for an `invalidate`, a `reread` or a `saturate` disagrees at the state of that step: the
/// entry is missing from the covered set, the tenure has seen no newer fence, and a key beside the entry stays
/// uncovered. One that asks a fill of the coverage alone admits it ahead of the tenure's first fence.
#[test]
fn a_driver_that_drops_a_call_fails_at_the_state_of_that_step() {
    each_fails! { Driver::CoverDropped;
        "successorRefusesAckedFill", "state 7: covered set of tenure 1", |_trace| {};
    }
    each_fails! { Driver::CoverDropped;
        "heldEntriesShareOneWrite", "state 8: covered set of tenure 1", |_trace| {};
    }
    each_fails! { Driver::HeldWriteDropped;
        "heldEntriesShareOneWrite", "state 10: requests in flight", |_trace| {};
    }
    each_fails! { Driver::RereadDropped;
        "coverLosesToSuccessorFence", "state 16: withdrawal of tenure 1", |_trace| {};
    }
    each_fails! { Driver::SaturationDropped;
        "saturateAfterReject", "state 10: covered set of tenure 1", |_trace| {};
    }
    each_fails! { Driver::GateDropped;
        "successorRefusesAckedFill", "state 0: admissible fills of tenure 1", |_trace| {};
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

/// Each edit to one compared variable of a recorded state, made alone, fails its trace on the component the row names:
/// at the state it changes, or for a request's basis and value at the step that sends the request.
#[test]
fn an_altered_coverage_trace_fails_at_the_state_it_changes() {
    const REFUSES: &str = "successorRefusesAckedFill";
    each_fails! { Driver::Faithful;
        REFUSES, "state 2: page 0", |trace| of(var(trace, 2, "pages"), 0)["fence"] = int(2);
        REFUSES, "state 2: page 0", |trace| of(var(trace, 2, "pages"), 0)["ver"] = int(2);
        REFUSES, "state 8: page 0", |trace| of(var(trace, 8, "pages"), 0)["entries"] = empty();
        REFUSES, "state 8: page 0", |trace| of(var(trace, 8, "pages"), 0)["sat"] = true.into();
        REFUSES, "state 2: commits of page 0",
            |trace| of(var(trace, 2, "results"), 0)["ok"] = false.into();
        REFUSES, "state 3: fenced pages of tenure 1",
            |trace| *of(var(trace, 3, "fenced"), 0) = empty();
        REFUSES, "state 3: known pages of tenure 1",
            |trace| of(of(var(trace, 3, "known"), 0), 0)["ver"] = int(2);
        REFUSES, "state 7: covered set of tenure 1",
            |trace| of(var(trace, 7, "cov"), 0)["entries"] = empty();
        REFUSES, "state 12: covered set of tenure 2",
            |trace| of(var(trace, 12, "cov"), 1)["entries"] = empty();
        "successorRefusesAckedFillsOnBothPages", "state 10: saturated pages of tenure 1",
            |trace| of(var(trace, 10, "cov"), 0)["sat"] = set(&[int(1)]);
        REFUSES, "state 7: entries of tenure 1",
            |trace| of(var(trace, 7, "cov"), 0)["entries"] = set(&[tuple(1, 1), tuple(1, 2)]);
        "newerFenceWithdraws", "state 4: withdrawal of tenure 1",
            |trace| *var(trace, 4, "withdrawn") = empty();
        "successorAdmitsUncoveredKey", "state 7: admitted fill",
            |trace| *var(trace, 7, "resident") = empty();
        REFUSES, "state 16: refused fills", |trace| *var(trace, 16, "refused") = empty();
        REFUSES, "state 9: acknowledgments", |trace| var(trace, 9, "acks")["#set"][0]["id"] = int(2);
        "confirmAfterFenceTimeout", "state 6: adoptions",
            |trace| var(trace, 6, "adoptions")["#set"][0]["basis"] = int(1);
        REFUSES, "state 7: requests in flight",
            |trace| var(trace, 7, "inflight")["#set"][0]["page"] = int(1);
        REFUSES, "state 7: requests in flight",
            |trace| var(trace, 7, "inflight")["#set"][0]["k"] = int(3);
        REFUSES, "state 8: write of request 3",
            |trace| var(trace, 7, "inflight")["#set"][0]["at"] = int(2);
        REFUSES, "state 8: write of request 3",
            |trace| var(trace, 7, "inflight")["#set"][0]["value"]["entries"] = empty();
        REFUSES, "state 8: requests awaiting a reply", |trace| *var(trace, 8, "pending") = empty();
        REFUSES, "state 9: count of requests", |trace| *var(trace, 9, "nextId") = int(5);
        "coverLosesToSuccessorFence", "state 15: re-reads behind a failed condition",
            |trace| *var(trace, 15, "stale") = empty();
        "saturateAfterReject", "state 9: re-reads behind a size rejection",
            |trace| *var(trace, 9, "oversized") = empty();
        "saturateAfterReject", "state 9: re-reads behind a size rejection",
            |trace| var(trace, 9, "oversized")["#set"][0]["page"] = int(1);
        "saturateAfterReject", "state 9: re-reads behind a size rejection",
            |trace| var(trace, 9, "oversized")["#set"][0]["k"] = int(3);
        REFUSES, "state 8: requests awaiting a reply",
            |trace| var(trace, 8, "pending")["#set"][0]["k"] = int(3);
        "rereadAfterCondition", "state 13: cover end Ok(Rebased)",
            |trace| *var(trace, 13, "withdrawn") = set(&[int(1)]);
        REFUSES, "state 5: keys of cov",
            |trace| var(trace, 5, "cov")["#map"].as_array_mut().unwrap().truncate(1);
        REFUSES, "state 5: keys of cov", |trace| {
            let map = var(trace, 5, "cov")["#map"].as_array_mut().unwrap();
            map.push(serde_json::json!([int(3), map[0][1]]));
        };
        REFUSES, "state 1: model state: unknown variant `claim`, expected one of `fence`, `confirm`, `cover`",
            |trace| var(trace, 1, "inflight")["#set"][0]["kind"] = "claim".into();
    }
}

/// The states inside a fence call of tenure 2 are compared in their places, for the store, for tenure 1 and for tenure
/// 2 as it was read ahead of the call: behind the call's read, behind its write, and behind each step that tenure 1
/// takes there.
#[test]
fn an_altered_state_inside_a_fence_call_fails_at_that_state() {
    const BEFORE: &str = "successorFenceBeforeCover";
    each_fails! { Driver::Faithful;
        "fenceLosesRace", "state 8: requests in flight",
            |trace| *var(trace, 8, "inflight") = empty();
        "fenceLosesRace", "state 9: page 0", |trace| of(var(trace, 9, "pages"), 0)["fence"] = int(2);
        "fenceLosesRace", "state 10: acknowledgments", |trace| *var(trace, 10, "acks") = empty();
        "fenceLosesRace", "state 11: write of request 4",
            |trace| var(trace, 10, "inflight")["#set"][0]["value"]["fence"] = int(1);
        BEFORE, "state 9: page 0", |trace| of(var(trace, 9, "pages"), 0)["fence"] = int(1);
        BEFORE, "state 10: known pages of tenure 2",
            |trace| of(of(var(trace, 10, "known"), 1), 0)["ver"] = int(1);
        BEFORE, "state 12: covered set of tenure 1",
            |trace| of(var(trace, 12, "cov"), 0)["entries"] = empty();
        BEFORE, "state 12: withdrawal of tenure 1",
            |trace| *var(trace, 12, "withdrawn") = set(&[int(2)]);
    }
    let kept = |trace: &mut Value| *var(trace, 12, "withdrawn") = empty();
    let (page, fence) = (0, FENCES[2]);
    let newer = Withdraw::NewerFence { page, fence };
    let refused = format!("state 12: cover end Err({newer:?})");
    assert_eq!(failure(BEFORE, Driver::Faithful, kept), refused);
}

/// At a ruled difference the client is held to the model's set less each ruled pair of the state: a model state without
/// one of them fails there, also where the client's set holds it, and so does one with another or a further one. A stale mark
/// behind a withdrawal stands at the states of [`LEFT`] alone, and no other beside it. The request that
/// `saturationCoveredInFlight` leaves in flight is held to its value behind the last state.
#[test]
fn a_ruled_difference_that_does_not_show_fails_at_its_state() {
    each_fails! { Driver::Faithful;
        "rereadAfterCondition", "state 9: re-reads behind a failed condition",
            |trace| *var(trace, 9, "stale") = empty();
        "saturateAfterReject", "state 12: entries of tenure 1",
            |trace| of(var(trace, 12, "cov"), 0)["entries"] = set(&[tuple(3, 1)]);
        "saturationCoveredInFlight", "state 10: entries of tenure 1",
            |trace| of(var(trace, 10, "cov"), 0)["entries"] = empty();
        "saturationCoveredInFlight", "state 10: write of request 4",
            |trace| var(trace, 10, "inflight")["#set"][0]["value"]["sat"] = false.into();
        "coverLosesToSuccessorFence", "state 16: stale marks behind a withdrawal",
            |trace| *var(trace, 16, "stale") = empty();
        "newerFenceWithdraws", "state 4: stale marks behind a withdrawal",
            |trace| *var(trace, 4, "stale") = set(&[tuple(1, 0)]);
        "rereadAfterCondition", "state 9: re-reads behind a failed condition",
            |trace| *var(trace, 9, "stale") = set(&[tuple(1, 0), tuple(1, 1)]);
        "saturateAfterReject", "state 12: entries of tenure 1",
            |trace| of(var(trace, 12, "cov"), 0)["entries"] = set(&[tuple(1, 1), tuple(3, 1)]);
        "coverLosesToSuccessorFence", "state 16: stale marks behind a withdrawal",
            |trace| *var(trace, 16, "stale") = set(&[tuple(1, 0), tuple(1, 1)]);
    }
    // Driven as the run of the ruled re-read, this trace's client waits with that re-read at the last ruled state.
    let held = edited("successorFenceBeforeCover", |trace| {
        *var(trace, 9, "stale") = set(&[tuple(1, 0)]);
        *var(trace, 10, "stale") = set(&[tuple(1, 0)]);
        *var(trace, 11, "stale") = empty();
    });
    let held = driven("rereadAfterCondition", &held, Driver::Faithful);
    assert_eq!(held.err().unwrap(), format!("state 11: {REREADS}"));
}

/// A write that holds its entry twice, past the page's cap of one, reads as no value of the model's and fails as the
/// request's write, where the same write with the entry once agrees.
#[test]
fn a_page_that_repeats_an_entry_reads_as_no_model_value() {
    let version = CacheVersion(1);
    let entry = (object(1), Interval::new(version, version).unwrap());
    let sent = |held: usize| {
        let cut = edited("rereadAfterCondition", |trace| cut(trace, 14));
        let mut replay = driven("rereadAfterCondition", &cut, Driver::Faithful).unwrap();
        let value = CoveragePage {
            fence: FENCES[1],
            entries: encode_entries(&[entry; 2][..held]),
            saturated: false,
            ..CoveragePage::default()
        };
        let (expect, value) = (Version::new(3).unwrap(), value.encode());
        let write = Write::Exact { expect, value };
        let _ = replay.requests.write(&Key::Page(shard(), 0), &write);
        replay.wrote(5)
    };
    assert_eq!(sent(1), Ok(()));
    assert_eq!(sent(2), Err("write of request 5".into()));
}

/// A trace that ends behind a cover's apply or reject and ahead of its reply agrees to its end, and nothing of it runs
/// again there. One that gives a fence request a second apply in its reply's place is refused at that state, and so are
/// one that takes a re-read of one kind as the other and one that ends inside a fence call.
#[test]
fn a_decided_request_waits_for_its_reply() {
    for name in ["successorRefusesAckedFill", "saturateAfterReject"] {
        let cut = edited(name, |trace| cut(trace, 8));
        let mut cut = driven(name, &cut, Driver::Faithful).unwrap();
        assert_eq!(cut.rest(), Ok(()));
        assert!(cut.at == 8 && !cut.held[&3].waits(), "{name}");
    }
    let unasked = "a decided fence request without its reply";
    for (name, at, step, error) in [
        ("newerFenceWithdraws", 3, "applyId(1)", unasked),
        (
            "rereadAfterCondition",
            13,
            "saturateId(4)",
            "no re-read waits",
        ),
        (
            "saturateAfterReject",
            10,
            "reread(1, 0)",
            "no re-read waits",
        ),
    ] {
        let other = edited(name, |trace| {
            trace["#meta"]["coverage"]["recipe"][at - 1] = step.into();
            let (action, _) = step.split_once('(').unwrap();
            trace["states"][at]["mbt::actionTaken"] = action.into();
        });
        let refused = driven(name, &other, Driver::Faithful).err().unwrap();
        assert_eq!(refused, format!("state {at}: {error}"), "{name}");
    }
    let unsent = "a fence write that the trace does not take";
    for (steps, error) in [(1, unsent), (2, unasked)] {
        let cut = edited("newerFenceWithdraws", |trace| cut(trace, steps));
        let refused = driven("newerFenceWithdraws", &cut, Driver::Faithful);
        let error = format!("state {}: {error}", steps + 1);
        assert_eq!(refused.err().unwrap(), error);
    }
}

/// A read put into the store's log fails at the step that reads next, or beside the calls of the state reached. A
/// withdrawal that the driver expects on another page fails at its state.
#[test]
fn a_further_read_or_another_withdrawal_fails_at_its_state() {
    const NEWER: &str = "newerFenceWithdraws";
    let reached = |name: &str, at: usize| {
        let trace = parsed(&edited(name, |_| ()), "coverage", MODEL).unwrap();
        let replay = opened(name, &trace, Driver::Faithful).unwrap();
        let replay = replay.through(at).unwrap();
        let _ = replay.requests.clone().read(&Key::Page(shard(), 1));
        replay
    };
    for (name, at, error) in [
        (NEWER, 0, "state 1: read of page 0"),
        (NEWER, 3, "state 4: read of page 0"),
        ("coverLosesToSuccessorFence", 15, "state 16: read of page 0"),
    ] {
        let read = reached(name, at).through(usize::MAX);
        assert_eq!(read.err().unwrap(), error, "{name}");
    }
    let mut last = reached(NEWER, 4);
    let beside = "state 4: a request beside the calls";
    assert_eq!(last.agree(), Err(beside.into()));
    let (page, fence) = (1, FENCES[2]);
    last.latched[0] = Withdraw::NewerFence { page, fence };
    let other = "state 4: withdrawal of tenure 1";
    assert_eq!(last.agree(), Err(other.into()));
}

/// A store whose shard record has a third page, another generation or another shard is refused, the first with its
/// pages as they were created.
#[test]
fn a_shard_record_of_another_world_is_refused_ahead_of_any_request() {
    let (name, json, ..) = RUNS[4];
    let trace = parsed(json, "coverage", MODEL).unwrap();
    let refused = |other: ShardRecord| {
        let store = Shared::new();
        client(&store).create_shard(other).unwrap();
        let refused = Replay::new(name, &trace, Driver::Faithful, (&store, &other));
        let error = "a shard record of another world";
        assert_eq!(refused.err().unwrap(), error);
        store
    };
    let pages = 3.try_into().unwrap();
    let store = refused(ShardRecord { pages, ..world() });
    let generation = ShardGeneration::new(4).unwrap();
    refused(ShardRecord {
        generation,
        ..world()
    });
    let other = Shard::new(8).unwrap();
    refused(ShardRecord {
        shard: other,
        ..world()
    });
    assert_eq!(store.0.borrow().commit_count(&Key::Page(shard(), 2)), 1);
}

/// Ends `trace` behind its first `steps` steps, with a record that says so.
fn cut(trace: &mut Value, steps: usize) {
    let states = trace["states"].as_array_mut().unwrap();
    states.truncate(steps + 1);
    let record = &mut trace["#meta"]["coverage"];
    record["recipe"].as_array_mut().unwrap().truncate(steps);
    record["steps"] = steps.into();
}

/// A trace of another model text, one whose step count is not its recipe's length or whose states are not one more, one
/// of another recipe than its run's, in its arguments alone or in its length, and one that records another action than
/// its recipe's are refused by name ahead of the replay, also where an earlier state disagrees. A trace that holds
/// another record beside the pinned one in an ITF form is refused as well.
#[test]
fn a_coverage_trace_of_another_model_text_step_count_or_recipe_is_refused() {
    const NEWER: &str = "newerFenceWithdraws";
    each_fails! { Driver::Faithful;
        NEWER, "fixture model digest",
            |trace| trace["#meta"]["coverage"]["model_sha256"] = "stale".into();
        NEWER, "fixture steps", |trace| trace["states"].as_array_mut().unwrap().truncate(4);
        NEWER, "fixture steps", |trace| trace["#meta"]["coverage"]["steps"] = 3.into();
        NEWER, "fixture recipe", |trace| cut(trace, 3);
        "successorAdmitsUncoveredKey", "fixture recipe",
            |trace| trace["#meta"]["coverage"]["recipe"][16] = "fill(1, 2, 1)".into();
        NEWER, "state 2: recipe",
            |trace| trace["states"][2]["mbt::actionTaken"] = "rejectId".into();
        NEWER, "state 4: recipe", |trace| {
            *var(trace, 1, "pages") = Value::Null;
            trace["states"][4]["mbt::actionTaken"] = "reread".into();
        };
    }
    let beside = edited(NEWER, |trace| {
        let mut other = trace.clone();
        other["#meta"]["coverage"]["recipe"][0] = "fence(2, 1)".into();
        trace["#map"] = serde_json::json!([["#meta", other["#meta"]], ["states", other["states"]]]);
    });
    let refused = replay(NEWER, &beside, Driver::Faithful);
    assert_eq!(refused.unwrap_err(), "fixture #map");
}

/// Quint makes each recipe's trace again; the committed fixture must equal it byte for byte, so the workspace replay
/// of the committed fixtures replays the model's traces.
#[test]
#[ignore = "generated coverage traces; the quint lane runs it with Quint on PATH"]
fn generated_coverage_traces_replay() {
    use crate::bind::fixture::ReplayScratch;

    let traces = ReplayScratch::tool("coverage", "coverage_fixtures", &[]);
    let mut steps = 0;
    for (name, committed, ..) in RUNS {
        let generated = traces.trace(name);
        assert!(
            generated == committed,
            "{name}: the committed trace differs from the model's"
        );
        let replayed = replay(name, &generated, Driver::Faithful);
        let (reached, _) = replayed.unwrap_or_else(|error| panic!("{name}: {error}"));
        steps += reached;
    }
    println!(
        "core replay: traces={} actions={steps} agreement=all",
        RUNS.len()
    );
}
