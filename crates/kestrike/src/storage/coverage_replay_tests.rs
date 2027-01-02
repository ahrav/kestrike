//! Replays the coverage model's committed traces against the coverage client, the [`Fencing`] of two tenures over one
//! store.
//!
//! Each trace under `coverage_replay_fixtures` is one run of the coverage family, its recipe as the unchanged
//! `quint/coverage.qnt` takes it from a start with every page unfenced: twenty-one traces of 316 steps. The replay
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
//! A write that `cover_begin` returns replaces a re-read of its page that waits. The driver asks [`Fencing::awaits`]
//! for that re-read ahead of the write, where the client has to await it, and behind the write, where it must not. It
//! then runs the re-read beside the waiting write and hands `cover_end` its reply, which the client has to refuse as
//! [`Withdraw::Unpaired`]. The model has no step for the late reply.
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
//! - What the calls returned: `Done` exactly where the model adopts a fence or learns that a coverage write succeeded.
//!   A write of `invalidate` that succeeds answers `Done` and acknowledges its entry, held under the entry and the id
//!   that the driver keeps for the call; a write of `cover` that succeeds answers `Done` and acknowledges no held entry,
//!   as at state 18 of `secondEntryBehindAnUnknownWrite`.
//! - What waits on the calls: the covers that wait for the store or for their reply, and the count of requests; and the
//!   re-reads behind a failed condition and behind a size rejection. A fence's request is the driver's own entry, to
//!   which the call's write holds the client.
//! - Each request as the store received it: a write's page, the version it conditions on and its value, and the page of
//!   the one read of a fence or a re-read. A request that a trace leaves in flight runs behind the last state for this
//!   comparison alone.
//!
//! The covers that wait and the count of requests are the driver's own books of what the calls returned: a cover's id,
//! tenure, page and the entry of its step at each state, and its basis and value once, as the store receives its write.
//! The count is of the writes asked for, one below the model's `nextId`, and leaves re-reads out. The request that a
//! fencing awaits is asked for a re-read that a write replaces alone, and its own count of steps is read nowhere. Four
//! numbers stand under an offset: a page starts at version 1 where the model starts at 0, the store counts one commit
//! more of a page than the model, the one that created it, a fence is compared as its tenure's place among the sessions,
//! and an unfenced page has no known value where the model holds the empty page. A tenure's mark for a re-read is
//! compared while the tenure is live, since the model leaves it standing behind a withdrawal, where no action reads it;
//! [`LEFT`] names each state where one stands.
//!
//! On these traces the model and the client differ at two places, which [`RULED`] and [`KEPT`] name; the replay holds
//! the client to the model's set less the members named there for the state. The model keeps a re-read of a page open
//! where the client waits with none. It marks the page at a coverage write's timeout, where the client answers
//! [`Cover::Unresolved`], keeps its basis and issues no re-read; and it keeps the mark, or the rejected cover, at an
//! INVALIDATE whose write replaces the client's waiting re-read. The model keeps a page's entries in a tenure's coverage
//! beside the page's saturation, where the client removes them; the covered keys and the saturated pages agree there.
//!
//! # What is not compared or reached
//!
//! `resident` is read at a `fill` alone, since the client keeps no resident set: the eviction at an `invalidate` is
//! the owner's and has no tie to code here. The client holds no kind of a fence request, so a first fence and a
//! confirming one are compared as one kind, and the `k` and `v` of a fence request, 0 in the model, not at all.
//! `succeeded`, `timedOut`, `prevCov` and `turn` are compared nowhere, and `results` through the commits and the reply
//! to a write of `cover` alone.
//!
//! No trace takes a re-read behind a timeout; a `timeout` ahead of the store's application or behind a write that
//! failed its condition; a `reject` whose reply is lost or whose request stands over an earlier version than the
//! page's; a re-read behind a size rejection that finds a newer fence; an accepted re-read of a pair that its tenure
//! does not cover already, which the model has none of; an INVALIDATE of tenure 2, of a tenure with a page unfenced or
//! on a page the tenure knows saturated; an INVALIDATE of a second key, or a `cover`, over a waiting re-read; a
//! `saturate` of a rejected cover whose re-read a write replaced, which the model admits and the client cannot take; an
//! `invalidate` of a second key behind an unknown outcome with no `hold` ahead of it, where the client saturates the
//! page in memory and the model does not; or a fence of a page that the store holds saturated over an acknowledged
//! INVALIDATE of an earlier tenure. No trace holds a fence step inside another fence call, which the driver refuses also
//! where that fence would end at its read, or two covers of one tenure in flight, where the model and the client each
//! await a reply for each page. [`Fencing::cover_reread`], by which a host re-reads a page behind a write that ended
//! unresolved, is not driven. [`Fencing::fence_all`], which reads the pages still unfenced, unless already withdrawn, in
//! whole admitted groups until a result check withdraws, ahead of its first write, is not driven. The model has no
//! recovery step, so no trace reaches a warm load. No trace takes a `repeat` or an `answer`.
//!
//! # In a joint trace
//!
//! [`Replay::joined`] gives this driver to the replay of a join with the preservation model. Tenure 2 is then the
//! successor of a takeover, whose own [`Fencing::fenced`] fences the pages, and its fencing is read once that call
//! has returned. Ahead of the first reply a fencing that fenced no page stands for it, and at that reply the part of the
//! returned one that belongs to the page of the reply. Behind the loss of its host tenure 1 is compared on, by the
//! fencing that the driver keeps, since the model keeps that tenure's variables. A write that it prepared ahead of the
//! loss is then sent by the client that the driver keeps.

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
use super::keyops_replay_tests::{altered, plain};
use super::page_coverage::{
    ACK_ON_UNKNOWN, Cover, Fencing, Interval, PageReply, PageRequest, Progress, SHRINKS,
    UNBOUND_REPLIES, Withdraw, decode_entries, encode_entries, page_len,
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
static RUNS: [(&str, &str, usize, &str); 21] = runs![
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
    "invalidateOverAConditionReread": 17, "202b578386b7af99835b0d7ccd22811f8a67fe6f8f339fd4b9e70b646f11e173";
    "invalidateOverARejectionReread": 13, "76ec19b3f4ff01e5a616b143fb998e9673ddf638f33d2759604d82c905ce01c9";
    "secondEntryBehindAnUnknownWrite": 19, "28b8cffd25fe3ebf942f665353ca07b2bd870a2f49a1d90381797b0d02269fcc";
    "secondEntryAloneBehindAnUnknownWrite": 18, "c5af11b30a4c742d7bd49b713f3adf5017c6efea04dad972f0b46161e917a036";
];
/// The steps of the committed traces that take each action but `repeat` and `answer`, counting the step alternatives
/// plus `submit` and `withdraw`: eleven of the thirteen alternatives of the model's `step`, and those two, which run
/// inside others.
const TAKEN: [(&str, usize); 13] = [
    ("applyId", 92),
    ("cover", 6),
    ("fence", 64),
    ("fill", 19),
    ("hold", 7),
    ("invalidate", 25),
    ("rejectId", 2),
    ("replyId", 88),
    ("reread", 6),
    ("saturateId", 1),
    ("submit", 95),
    ("timeoutId", 6),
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
/// The two differences that show on these traces, a re-read that the model alone keeps open ([`REREADS`], and [`KEPT`]
/// behind a size rejection) and entries beside a saturation ([`ENTRIES`]), and where the first shows on a trace of the
/// joins. The pair is a tenure and a page for the first, and a key and a version for the second.
const RULED: [Ruled; 16] = [
    ("witnessLostReplyExcluded", 8..=18, REREADS, (1, 0)),
    ("rereadAfterCondition", 9..=11, REREADS, (1, 0)),
    ("saturateAfterReject", 10..=12, ENTRIES, (1, 1)),
    ("saturationCoveredInFlight", 10..=10, ENTRIES, (1, 1)),
    ("heldEntriesShareOneWrite", 9..=20, ENTRIES, (1, 1)),
    ("heldEntriesShareOneWrite", 9..=20, ENTRIES, (3, 1)),
    ("heldBesideAWriteLeavesWithTheNext", 9..=14, ENTRIES, (1, 1)),
    ("heldBesideAWriteLeavesWithTheNext", 9..=14, ENTRIES, (3, 1)),
    ("invalidateOverAConditionReread", 9..=11, REREADS, (1, 0)),
    ("invalidateOverAConditionReread", 13..=14, REREADS, (1, 0)),
    ("secondEntryBehindAnUnknownWrite", 10..=13, REREADS, (1, 0)),
    ("secondEntryBehindAnUnknownWrite", 11..=19, ENTRIES, (1, 1)),
    ("secondEntryBehindAnUnknownWrite", 11..=19, ENTRIES, (3, 1)),
    (
        "secondEntryAloneBehindAnUnknownWrite",
        9..=12,
        REREADS,
        (1, 0),
    ),
    (
        "secondEntryAloneBehindAnUnknownWrite",
        10..=18,
        ENTRIES,
        (1, 1),
    ),
    (
        "secondEntryAloneBehindAnUnknownWrite",
        10..=18,
        ENTRIES,
        (3, 1),
    ),
];
const REREADS: &str = "re-reads behind a failed condition";
const ENTRIES: &str = "entries of tenure 1";
/// The trace on which the model alone keeps a rejected cover, since a write replaced the client's re-read behind it,
/// its states and the whole cover.
const KEPT: (&str, RangeInclusive<usize>, Listed) = (
    "invalidateOverARejectionReread",
    10..=13,
    (3, 1, 0, Some((1, 1))),
);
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

/// What stands for the model's tenures and keys in the world of a replay.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Names {
    /// The fence of no tenure, and the session of each of the model's two.
    pub(crate) fences: [u64; 3],
    /// The object key of each of the model's keys, on page [`page_of`] of it, and of 4 and 5, which no step names.
    pub(crate) object: fn(i64) -> [u8; 32],
}

impl Names {
    /// The model's pair for the versions `at` of `key`.
    fn pair(&self, key: &[u8; 32], at: Interval) -> (i64, i64) {
        let k = KEYS.into_iter().find(|k| (self.object)(*k) == *key);
        let v = (at.low() == at.high()).then_some(at.low().0 as i64);
        (k.unwrap_or(-1), v.unwrap_or(-1))
    }

    fn entry(&self, (k, v): (i64, i64)) -> ([u8; 32], Interval) {
        let version = CacheVersion(v as u64);
        ((self.object)(k), Interval::new(version, version).unwrap())
    }

    /// A key of page `p` that no step names, so a coverage covers it exactly where it holds the page saturated.
    fn further(&self, p: u16) -> [u8; 32] {
        (self.object)(5 - i64::from(p))
    }
}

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
    /// The store takes the write of a tenure whose host is gone, whatever version the write expects.
    StaleTaken,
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
    fn of(names: &Names, value: &CoveragePage, version: Version) -> Self {
        let fence = names.fences.iter().position(|fence| *fence == value.fence);
        let entries = decode_entries(&value.entries);
        let entries = entries.map(|held| pairs(held.iter().map(|(key, at)| names.pair(key, *at))));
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

/// The page of the model's key `k`.
fn page_of(k: i64) -> i64 {
    (k - 1) % i64::from(PAGES)
}

/// The key that the model's key `k` stands for, on page [`page_of`] `k`.
fn object(k: i64) -> [u8; 32] {
    let nth = (k - 1) / i64::from(PAGES);
    super::page_coverage::key_on(page_of(k) as u16, record().pages, nth as usize)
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
    /// The model state `state`, whose variables stand under `prefix`, or the variable that is missing or whose keys are
    /// not the model's pages and tenures. A variable outside its type fails the state without its name.
    fn read(state: &Value, prefix: &str) -> Result<Self, String> {
        let own = |(name, value): (&String, &Value)| {
            let name = name.strip_prefix(prefix)?;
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
        // The comparisons list a request by its id, without the version it conditions on and its value.
        for (variable, requests) in [
            ("inflight", &read.inflight),
            ("pending", &read.pending),
            ("oversized", &read.oversized),
        ] {
            let ids: BTreeSet<i64> = requests.iter().map(|request| request.id).collect();
            if ids.len() != requests.len() {
                return Err(format!("{variable} holds a request twice"));
            }
        }
        Ok(read)
    }
}

/// One step of a recipe. A request goes by the model's id. A `Keep` is a step of a joint trace that this model does not
/// take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    Keep,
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
pub(crate) struct Interleaving {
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

/// Whether `read` found no page that a tenure wrote: no record, or the empty page at its first version, which is how
/// `Client::unwritten` judges the key one past a record's page count.
fn unwritten(read: &Result<Option<Item>, Unavailable>) -> bool {
    match read {
        Ok(None) => true,
        Ok(Some(item)) => {
            let page = CoveragePage::decode(&item.value);
            item.version == Version::FIRST && page.is_ok_and(|page| page.blank())
        }
        Err(Unavailable) => false,
    }
}

impl Store for Interleaving {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        let read = self.store.read(key);
        if let Key::Page(_, page) = *key {
            // A takeover's fence reads the key one past the record's page count behind its last page write. The model
            // holds the pages of the count, so that read is no step of it where it finds no page that a tenure wrote:
            // the driver passes over one such read in a call, behind the call's last page write (`takeover_past`). Any
            // other answer to it, an earlier or a second read of that key, and a read of any other key past the count
            // is a read that the trace does not take.
            let past = page == PAGES && unwritten(&read);
            self.inside(|replay| match replay.unread {
                true if past => replay.takeover_past(),
                true => replay.takeover_read(page),
                false => replay.fence_read(),
            });
        }
        read
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        let outcome = self.store.write(key, write);
        if let Key::Page(_, page) = *key {
            self.inside(|replay| match replay.unread {
                true => replay.takeover_written(page),
                false => replay.fence_written(),
            });
        }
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
    fn new(session: &super::Session, record: &ShardRecord, store: &Recorder) -> Self {
        let inside = Rc::new(RefCell::new(None));
        let store = Interleaving {
            store: store.clone(),
            replay: Rc::clone(&inside),
        };
        Self {
            fencing: Fencing::new(record, session, INTERVALS).unwrap(),
            client: Client::open(store, MemLog::default()).unwrap(),
            inside,
        }
    }

    fn seen(&mut self, driver: Driver, names: &Names) -> Seen {
        let latched = self.fencing.fence(&mut self.client, PAGES).unwrap_err();
        Seen::of(&self.fencing, latched, (driver, names))
    }
}

impl Seen {
    /// This tenure's memory as it stands with `pages` alone fenced.
    fn part(mut self, pages: &BTreeSet<i64>) -> Self {
        for (p, known) in (0..).zip(&mut self.known) {
            known.take_if(|_| !pages.contains(&p));
        }
        let fenced = |(k, _): &(i64, i64)| pages.contains(&page_of(*k));
        self.covered.retain(fenced);
        self.entries.retain(fenced);
        self.saturated.retain(|p| pages.contains(p));
        if pages.len() < usize::from(PAGES) {
            self.admits.clear();
        }
        self
    }

    fn of(fencing: &Fencing, latched: Withdraw, (driver, names): (Driver, &Names)) -> Self {
        let coverage = fencing.partial();
        let covers = |key: [u8; 32]| coverage.covers(&key, CacheVersion(1));
        let admits = |k: &i64| match driver {
            Driver::GateDropped => !covers((names.object)(*k)),
            _ => fencing.admits(&(names.object)(*k), CacheVersion(1)),
        };
        let held = |k: i64| {
            let intervals = coverage.intervals_of(&(names.object)(k)).into_iter();
            intervals.map(move |at| names.pair(&(names.object)(k), at))
        };
        let known = |p: usize| {
            let read = fencing.known(p as u16)?;
            Some(Page::of(names, read.value(), read.version()))
        };
        Self {
            known: std::array::from_fn(known),
            covered: KEYS
                .filter(|k| covers((names.object)(*k)))
                .map(|k| (k, 1))
                .collect(),
            saturated: (0..PAGES)
                .filter(|p| covers(names.further(*p)))
                .map(i64::from)
                .collect(),
            entries: pairs(KEYS.flat_map(held)),
            admits: KEYS.filter(admits).map(|k| (k, 1)).collect(),
            latched,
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
pub(crate) struct Replay {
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
    /// The tenures, without the one whose fence call is on its way and without the successor of a joint trace, whose
    /// takeover holds its fencing.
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
    names: Names,
    /// Tenure 2 stands inside its takeover's call, which fences the pages in the place of a fence call of its own.
    unread: bool,
    /// The takeover's call on its way has had its one read of the key past the page count passed over.
    passed: bool,
    /// Tenure 1's host is gone. The model keeps its variables, and the driver its fencing and its client.
    lost: bool,
}

impl Replay {
    /// The driver of `trace` over `store`, which holds the shard of `record` as it was created. The sessions, the pages
    /// and the keys here are those of [`world`], so another record is refused ahead of any request. Both fencings are
    /// new. The store of a replay that fails is dropped: it stands, with its arms, where the replay stopped.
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
        let states = trace["states"].as_array().unwrap();
        let states = states_under(states, "coverageCase::coverage::")?;
        let requests = Recorder::new(store);
        let tenures = [1, 2].map(|t| Some(Tenure::new(&session(t), record, &requests)));
        let names = Names {
            fences: *FENCES,
            object,
        };
        let run = (name, states, steps);
        Ok(Self::over(run, driver, names, (store, requests), tenures))
    }

    fn over(
        (name, states, steps): (&str, Vec<State>, Vec<(String, Step)>),
        driver: Driver,
        names: Names,
        (store, requests): (&Shared, Recorder),
        mut tenures: [Option<Tenure>; 2],
    ) -> Self {
        // Each key lies on the page that the model gives it, and no step names the further key of a page.
        let on = |key: &[u8; 32]| i64::from(super::page_coverage::page_of(key, world().pages));
        let mut named = KEYS.map(|k| (k, (names.object)(k)));
        assert!(named.all(|(k, key)| on(&key) == page_of(k)), "a named key");
        for p in 0..PAGES {
            let further = names.further(p);
            let named = KEYS.into_iter().any(|k| (names.object)(k) == further);
            assert!(on(&further) == i64::from(p) && !named, "page {p}");
        }
        let unfenced = Fencing::new(&world(), &session(1), INTERVALS).unwrap();
        let live = Withdraw::NoPage { page: PAGES };
        let seen = tenures.each_mut().map(|tenure| match tenure {
            Some(tenure) => tenure.seen(driver, &names),
            None => Seen::of(&unfenced, live, (driver, &names)),
        });
        Self {
            name: name.into(),
            driver,
            states,
            steps,
            at: 0,
            taken: Vec::new(),
            store: store.clone(),
            requests,
            seen,
            latched: [live; 2],
            tenures,
            issued: 0,
            held: BTreeMap::new(),
            again: BTreeMap::new(),
            entries: BTreeSet::new(),
            refused: BTreeSet::new(),
            acks: BTreeSet::new(),
            adoptions: BTreeSet::new(),
            failed: None,
            names,
            unread: false,
            passed: false,
            lost: false,
        }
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
        tenure.ok_or_else(|| "a step of a tenure that the driver does not hold".into())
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
        let fence = self.names.fences[usize::try_from(fence).unwrap()];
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
        let reread = self.replaces(t, page_of(carried[0].0))?;
        let carried: Vec<_> = carried.iter().map(|held| self.names.entry(*held)).collect();
        match self.tenure(t)?.fencing.cover_begin(&carried) {
            Ok(Some(request)) => {
                self.hold(t, named, request);
                reread.map_or(Ok(()), |reread| self.replaced(t, reread))
            }
            refused => Err(format!("cover begin {refused:?}")),
        }
    }

    /// Ahead of a write of page `page` by tenure `t`: takes out the re-read of the page that waits, if one does. The
    /// fencing must await it until the write.
    fn replaces(&mut self, t: i64, page: i64) -> Result<Option<PageRequest>, String> {
        let here = |again: &Again| (again.t, i64::from(again.request.page())) == (t, page);
        let waits = self.again.iter().find(|(_, again)| here(again));
        let waits = waits.map(|(id, _)| *id);
        let Some(Again { request, .. }) = waits.and_then(|id| self.again.remove(&id)) else {
            return Ok(None);
        };
        match self.tenure(t)?.fencing.awaits(&request) {
            true => Ok(Some(request)),
            false => Err("waiting re-read awaited false".into()),
        }
    }

    /// Behind a write that tenure `t` issued in the place of `request`, a re-read of its page: runs the re-read and
    /// hands its reply to the fencing while the write waits. The fencing must no longer await that re-read and must
    /// refuse its reply as one that answers no request it awaits.
    fn replaced(&mut self, t: i64, request: PageRequest) -> Result<(), String> {
        let page = request.page();
        let tenure = self.tenure(t)?;
        let awaits = tenure.fencing.awaits(&request);
        let reply = request.run(&mut tenure.client);
        let late = tenure.fencing.cover_end(reply);
        self.read(page)?;
        match (awaits, late) {
            (false, Err(Withdraw::Unpaired)) => Ok(()),
            (awaits, late) => Err(format!("replaced re-read awaited {awaits}, late {late:?}")),
        }
    }

    fn act(&mut self, step: Step) -> Result<(), String> {
        let names = self.names;
        match step {
            Step::Keep => Ok(()),
            Step::Fence { .. } => Err("a fence inside a fence call".into()),
            Step::Invalidate { .. } | Step::Hold { .. } if self.driver == Driver::CoverDropped => {
                Ok(())
            }
            Step::Cover { .. } if self.driver == Driver::HeldWriteDropped => Ok(()),
            Step::Invalidate { t, k, v } => self.cover(t, (k, v), &[(k, v)]),
            Step::Hold { t, k, v } => {
                self.tenure(t)?.fencing.hold(names.entry((k, v)));
                self.entries.insert((t, k, v));
                Ok(())
            }
            Step::Cover { t, p } => {
                let known = self.tenure(t)?.fencing.known(p);
                let known = known.map(|read| Page::of(&names, read.value(), read.version()));
                let known = known.ok_or("a cover of an unfenced page")?;
                let owed = |(of, k, v): &(i64, i64, i64)| {
                    let here = *of == t && page_of(*k) == i64::from(p);
                    (here && !known.sat && !known.entries.contains(&(*k, *v))).then_some((*k, *v))
                };
                let owed: Vec<_> = self.entries.iter().filter_map(owed).collect();
                self.cover(t, (0, 0), &owed)
            }
            Step::Fill { t, k, v } => {
                let fencing = &self.tenure(t)?.fencing;
                let admits = fencing.admits(&(names.object)(k), CacheVersion(v as u64));
                self.answer((t, k, v), admits)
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

    /// Notes the answer to the fill `fill` of the next step, which the model must give as well.
    fn answer(&mut self, fill: (i64, i64, i64), admits: bool) -> Result<(), String> {
        if !admits {
            self.refused.insert(fill);
        }
        let agrees = self.states[self.at + 1].resident.contains(&fill) == admits;
        agrees.then_some(()).ok_or_else(|| "admitted fill".into())
    }

    /// The requests that the clients sent since the last look. A takeover reads and writes other records beside the
    /// pages, which its own replay compares.
    fn sent(&self) -> Vec<Request> {
        let mut sent = self.requests.take();
        if self.unread {
            sent.retain(|request| {
                matches!(
                    request,
                    Request::Read(Key::Page(..)) | Request::Write(Key::Page(..), _)
                )
            });
        }
        sent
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
        if self.driver == Driver::StaleTaken && self.lost {
            self.store.schedule(Arm::DoubleWin);
        }
        let standing = self.store.0.borrow().limit;
        self.store.0.borrow_mut().limit = limit.unwrap_or(standing);
        let reply = request.run(&mut self.tenure(t)?.client);
        self.store.0.borrow_mut().limit = standing;
        let call = Call::CoverDecided(entry, reply);
        self.held.insert(id, Held { t, page, call });
        // Every request behind the last comparison is this call's, inside a takeover as well.
        self.wrote(id, &self.requests.take())
    }

    /// Holds what the clients sent since the last look to one read of page `page`.
    fn read(&self, page: u16) -> Result<(), String> {
        let read = self.sent() == [Request::Read(Key::Page(shard(), page))];
        read.then_some(()).ok_or(format!("read of page {page}"))
    }

    /// Holds `sent`, what the clients sent since the last look, to one write, that of request `id` as the state reached
    /// holds it in flight: its page, the version it conditions on and its value.
    fn wrote(&self, id: i64, sent: &[Request]) -> Result<(), String> {
        let mut in_flight = self.states[self.at].inflight.iter();
        let asked = in_flight.find(|req| req.id == id);
        let agrees = match (asked, sent) {
            (Some(asked), [Request::Write(key, Write::Exact { expect, value })]) => {
                let value = CoveragePage::decode(value).unwrap();
                *key == Key::Page(shard(), asked.page as u16)
                    && expect.get() as i64 - 1 == asked.at
                    && Page::of(&self.names, &value, expect.next().unwrap()) == asked.value
            }
            _ => false,
        };
        agrees.then_some(()).ok_or(format!("write of request {id}"))
    }

    /// Hands `reply` to the fencing for the cover `id` of tenure `t` and entry `(k, v)`, and keeps what the call
    /// returned: an acknowledgment, the cover's next write or its re-read. An ended cover answers a lost reply
    /// [`Cover::Unresolved`], an accepted re-read behind a failed condition [`Cover::Rebased`] and one behind a size
    /// rejection the saturated write, and a withdrawing step answers with the newer fence of the cover's page. A cover
    /// that names no entry answers [`Cover::Done`] at the reply to a write that the model's store committed; every other
    /// answer is refused here, since the fencing keeps no trace of some.
    fn end(
        &mut self,
        step: Step,
        (t, id, (k, v)): (i64, i64, (i64, i64)),
        reply: PageReply,
    ) -> Result<(), String> {
        let withdraws = self.withdraws().then(|| self.newer(reply.page()));
        let decided = self.states[self.at].results.get(&id);
        let succeeds = matches!(step, Step::Reply(_)) && decided.is_some_and(|of| of.ok);
        match self.tenure(t)?.fencing.cover_end(reply) {
            Ok(Cover::Done) if k > 0 => {
                self.acks.insert(Ack { t, k, v, id });
            }
            Ok(Cover::Done) if succeeds => {}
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
        let wrote = self.wrote(id, &self.sent());
        wrote.map_err(|error| self.ahead(error))?;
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
    pub(crate) fn agree(&mut self) -> Result<(), String> {
        for (tenure, seen) in self.tenures.iter_mut().zip(&mut self.seen) {
            if let Some(tenure) = tenure {
                *seen = tenure.seen(self.driver, &self.names);
            }
        }
        if !self.sent().is_empty() {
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
            let stored = Page::of(
                &self.names,
                &CoveragePage::decode(&item.value).unwrap(),
                item.version,
            );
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
        let (name, states, kept) = KEPT;
        let kept_here = name == self.name && states.contains(&self.at);
        let mut rejected = asked(&st.oversized);
        let oversized = (!kept_here || rejected.remove(&kept)) && rejected == oversized;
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

/// The states of `trace`, whose variables of this model stand under `prefix`.
fn states_under(states: &[Value], prefix: &str) -> Result<Vec<State>, String> {
    let read =
        |(i, state)| State::read(state, prefix).map_err(|error| format!("state {i}: {error}"));
    states.iter().enumerate().map(read).collect()
}

/// This model's half of a joint trace, in which tenure 1 stands with both pages fenced at the initial state and tenure
/// 2 is the successor whose takeover fences them.
impl Replay {
    /// The driver of `trace` over `store`, whose shard stands as `record`. The model's variables stand under `prefix`,
    /// and `steps` holds this model's half of each step under the joint step's name. Tenure 1 runs under `first`. Its two
    /// fences are the model's requests 1 and 2.
    pub(crate) fn joined(
        (name, states, prefix): (&str, &[Value], &str),
        steps: Vec<(String, Step)>,
        (store, record): (&Shared, &ShardRecord),
        first: &super::Session,
        names: Names,
    ) -> Result<Self, String> {
        let mut states = states.to_vec();
        states.iter_mut().try_for_each(plain)?;
        let states = states_under(&states, prefix)?;
        let requests = Recorder::new(store);
        let mut tenure = Tenure::new(first, record, &requests);
        let (mut issued, mut adoptions) = (0, BTreeSet::new());
        for page in 0..PAGES {
            match tenure.fencing.fence(&mut tenure.client, page) {
                Ok(Progress::Done) => {}
                refused => return Err(format!("fence of page {page} {refused:?}")),
            }
            // One read of the page and one conditional write of it, which is the model's request.
            let key = Key::Page(shard(), page);
            match &requests.take()[..] {
                [
                    Request::Read(read),
                    Request::Write(written, Write::Exact { .. }),
                ] if (read, written) == (&key, &key) => {
                    issued += 1;
                }
                _ => return Err(format!("state 0: initial fence requests of page {page}")),
            }
            let p = i64::from(page);
            let basis = p + 1;
            adoptions.insert(Adoption { t: 1, p, basis });
        }
        let run = (name, states, steps);
        let tenures = [Some(tenure), None];
        let mut replay = Self::over(run, Driver::Faithful, names, (store, requests), tenures);
        (replay.issued, replay.adoptions) = (issued, adoptions);
        replay.agree()?;
        Ok(replay)
    }

    /// Lets the store take each write of tenure 1 that reaches it behind that tenure's loss, for a control.
    pub(crate) fn takes_stale(&mut self) {
        self.driver = Driver::StaleTaken;
    }

    /// Takes the next step, which is neither a fence nor the successor's fill, and compares.
    pub(crate) fn advance(&mut self) -> Result<(), String> {
        let step = self.next().ok_or("no step is left")?;
        self.take(step)
    }

    /// Takes the next step, the loss of tenure 1's host, and compares. A write that the tenure prepared ahead of the loss
    /// is sent behind it, by the client that the driver keeps.
    pub(crate) fn lose(&mut self) -> Result<(), String> {
        self.lost = true;
        self.take(Step::Keep)
    }

    /// Takes the next step, a fill that the serving tenure answered, and compares.
    pub(crate) fn answered(&mut self, admits: bool) -> Result<(), String> {
        let Some(Step::Fill { t, k, v }) = self.next() else {
            return Err(self.ahead("an answer to no fill"));
        };
        let answer = self.answer((t, k, v), admits);
        answer.map_err(|error| self.ahead(error))?;
        self.reach()
    }

    /// Runs `call`, a takeover through the store it is given, with this replay in that store's hands: behind each read
    /// and each write of a page it takes the model's step and compares.
    pub(crate) fn within<T>(
        mut self,
        call: impl FnOnce(Interleaving) -> T,
    ) -> (T, Result<Self, String>) {
        self.unread = true;
        self.passed = false;
        let store = self.requests.clone();
        let replay = Rc::new(RefCell::new(Some(self)));
        let ended = call(Interleaving {
            store,
            replay: Rc::clone(&replay),
        });
        let mut replay = replay
            .take()
            .expect("the call leaves the replay with the store");
        let failed = replay.failed.take();
        (ended, failed.map_or(Ok(replay), Err))
    }

    /// Behind the takeover's read of the key one past the page count, where the key holds no page that a tenure
    /// wrote. The model takes no step for it. The driver passes over it once in a call, where the model has applied
    /// the write of every page fence of that call, and holds it to the one request sent since the last look.
    fn takeover_past(&mut self) -> Result<(), String> {
        let written = |held: &Held| matches!(held.call, Call::FenceDecided);
        let asked = |held: &Held| matches!(held.call, Call::FenceAsks);
        let behind = self.held.values().filter(|held| written(held)).count() == usize::from(PAGES)
            && !self.held.values().any(asked);
        if self.passed || !behind {
            return Err(self.ahead(format!(
                "a read of page {PAGES} that the trace does not take"
            )));
        }
        self.passed = true;
        self.read(PAGES).map_err(|error| self.ahead(error))
    }

    /// Behind the takeover's read of page `page`: the steps that the model takes ahead of its page fences, and the
    /// `fence` of this page, which submits a write.
    fn takeover_read(&mut self, page: u16) -> Result<(), String> {
        self.read(page).map_err(|error| self.ahead(error))?;
        while self.next() == Some(Step::Keep) {
            self.take(Step::Keep)?;
        }
        if self.next() != Some(Step::Fence { t: 2, p: page }) {
            return Err(self.ahead(format!(
                "a read of page {page} that the trace does not take"
            )));
        }
        self.issued += 1;
        let (t, call) = (2, Call::FenceAsks);
        self.held.insert(self.issued, Held { t, page, call });
        self.reach()
    }

    /// Behind the takeover's write of page `page`: the model's `apply` of that request, and then the writes of tenure 1
    /// that reach the store behind it.
    fn takeover_written(&mut self, page: u16) -> Result<(), String> {
        let asks = |held: &Held| held.page == page && matches!(held.call, Call::FenceAsks);
        let asked = self.held.iter().find(|(_, held)| asks(held));
        let id = asked.map(|(id, _)| *id);
        let Some(id) = id.filter(|id| self.next() == Some(Step::Apply(*id))) else {
            return Err(self.ahead(format!(
                "a write of page {page} that the trace does not take"
            )));
        };
        let wrote = self.wrote(id, &self.sent());
        wrote.map_err(|error| self.ahead(error))?;
        self.held.get_mut(&id).expect("found above").call = Call::FenceDecided;
        self.reach()?;
        while let Some(Step::Apply(id)) = self.next() {
            let late = self.held.get(&id);
            if !late.is_some_and(|held| matches!(held.call, Call::CoverAsks(..))) {
                break;
            }
            self.take(Step::Apply(id))?;
        }
        Ok(())
    }

    /// Takes the replies to the takeover's page writes, which its call has brought. `fencing` is what the call returned:
    /// behind each reply tenure 2 is compared by its part that belongs to the pages replied to so far.
    pub(crate) fn fenced(&mut self, fencing: &Fencing) -> Result<(), String> {
        let mut pages = BTreeSet::new();
        while let Some(Step::Reply(id)) = self.next() {
            let Some(Call::FenceDecided) = self.held.get(&id).map(|held| &held.call) else {
                break;
            };
            let held = self.held.remove(&id).expect("found above");
            let (t, p) = (held.t, i64::from(held.page));
            self.adoptions.insert(Adoption { t, p, basis: id });
            pages.insert(p);
            let live = Withdraw::NoPage { page: PAGES };
            self.seen[1] = Seen::of(fencing, live, (self.driver, &self.names)).part(&pages);
            let decided = |held: &Held| matches!(held.call, Call::FenceDecided);
            if !self.held.values().any(decided) {
                self.sent();
                self.unread = false;
            }
            self.reach()?;
        }
        match self.unread {
            true => Err(self.ahead("a fence of the takeover without its reply")),
            false => Ok(()),
        }
    }

    /// Reads tenure 2 from `fencing`, the one that its owner serves under, for the next comparison.
    pub(crate) fn serves_under(&mut self, fencing: Option<&Fencing>) -> Result<(), String> {
        let fencing = fencing.ok_or("successor fencing missing")?;
        let live = Withdraw::NoPage { page: PAGES };
        self.seen[1] = Seen::of(fencing, live, (self.driver, &self.names));
        Ok(())
    }

    /// Whether the stored page of the model's key `k` covers it at version 1.
    pub(crate) fn stands(&self, k: i64) -> bool {
        let store = self.store.0.borrow();
        let item = store.current(&Key::Page(shard(), page_of(k) as u16));
        let item = item.expect("the shard's page");
        let page = CoveragePage::decode(&item.value).expect("a coverage page");
        let page = Page::of(&self.names, &page, item.version);
        page.sat || page.entries.contains(&(k, 1))
    }

    /// The count of the INVALIDATEs that the tenures acknowledged.
    pub(crate) fn acknowledged(&self) -> usize {
        self.acks.len()
    }

    /// The index of the state reached.
    pub(crate) fn reached(&self) -> usize {
        self.at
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

/// The compared projections of each committed trace agree with those of the client and the store at its initial state
/// and after each of its steps, as [`RUNS`] counts them, with [`RULED`] and [`KEPT`] applied, whose differences show at
/// each of their states. The marks that the model leaves behind a withdrawal are checked separately, by [`LEFT`]. The
/// traces take the actions of the model as [`TAKEN`] counts them, and the model's text holds each definition of
/// [`TRANSCRIBED`].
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

/// The client under each of three planted defects disagrees at a named state: one that answers `Done` for a cover whose
/// reply was lost, which acknowledges the cover's entry or, where the cover names none, ends it as a success, one whose
/// merge keeps the new entry alone, so a second entry does not saturate the page, and one that takes each reply for the
/// one it awaits, so the late reply of a replaced re-read rebases the page under the write that replaced it.
#[test]
fn a_client_with_a_planted_defect_fails_at_a_named_state() {
    for (plant, name, error) in [
        (
            &ACK_ON_UNKNOWN,
            "rereadAfterCondition",
            "state 9: acknowledgments",
        ),
        (
            &ACK_ON_UNKNOWN,
            "secondEntryBehindAnUnknownWrite",
            "state 10: cover end Ok(Done)",
        ),
        (
            &SHRINKS,
            "saturationCoveredInFlight",
            "state 10: write of request 4",
        ),
        (
            &UNBOUND_REPLIES,
            "invalidateOverAConditionReread",
            "state 13: replaced re-read awaited true, late Ok(Rebased)",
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
        "invalidateOverARejectionReread", "state 10: re-reads behind a size rejection",
            |trace| *var(trace, 10, "oversized") = empty();
        "invalidateOverARejectionReread", "state 10: re-reads behind a size rejection", |trace| {
            let rejected = var(trace, 10, "oversized")["#set"].as_array_mut().unwrap();
            let mut other = rejected[0].clone();
            other["id"] = int(2);
            rejected.push(other);
        };
        "invalidateOverARejectionReread", "state 10: re-reads behind a size rejection",
            |trace| var(trace, 10, "oversized")["#set"][0]["id"] = int(4);
        "invalidateOverARejectionReread", "state 10: re-reads behind a size rejection",
            |trace| var(trace, 10, "oversized")["#set"][0]["k"] = int(3);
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
        replay.wrote(5, &replay.sent())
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
/// withdrawal that the driver expects on another page fails at its state. A re-read that the client awaits no longer,
/// since a further one of the page took its place, fails at the write that replaces it.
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
    const OVER: &str = "invalidateOverAConditionReread";
    let trace = parsed(&edited(OVER, |_| ()), "coverage", MODEL).unwrap();
    let waits = opened(OVER, &trace, Driver::Faithful).unwrap();
    let mut waits = waits.through(12).unwrap();
    let further = waits.tenure(1).unwrap().fencing.cover_reread(0);
    assert!(matches!(further, Ok(Some(_))), "{further:?}");
    let unasked = waits.through(usize::MAX).err().unwrap();
    assert_eq!(unasked, "state 13: waiting re-read awaited false");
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
