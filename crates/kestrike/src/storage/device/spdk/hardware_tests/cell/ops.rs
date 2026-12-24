//! The three operations of the owner seam (fill, invalidate, read) and their implementation over an open volume.

use std::collections::BTreeMap;

use super::owner::{Marks, Tenure};
use crate::index::ShardIndex;
use crate::storage::seeded::SplitMix64;
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_cycle::{Rig, RigVolume};
use crate::storage::{
    BeginError, CacheVersion, Decision, FillPublishError, FillReserveError, Grant, InvalidateError,
    LookupError, MaintainError, Maintained, MetadataOutcome, ReadEvent, ReadOp, ReadRefusal,
    ReadStatus, Readiness, ReceiveError, Registration, Storage, VerifiedReadInfo, WorkBudget,
    WritableFill,
};

pub(crate) const TRIES: usize = 2;
pub(crate) const SHARDS: usize = 1;
pub(crate) const STAGED_LIMIT: usize = 1 << 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Op {
    Get,
    Fill,
    Invalidate,
    /// `Replace` runs as a fill at the request's version.
    Replace,
}

/// `Mismatched` ends a get whose read handed off a chunk that differs from the pattern or more bytes than its class holds, or completed with another key, version, split or length. `Error` ends any other operation that did not complete.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    Hit,
    Miss,
    Acked,
    Refused,
    Error,
    Mismatched,
}

impl Op {
    pub(crate) const ALL: [Self; 4] = [Self::Get, Self::Fill, Self::Invalidate, Self::Replace];

    pub(crate) const fn index(self) -> usize {
        match self {
            Self::Get => 0,
            Self::Fill => 1,
            Self::Invalidate => 2,
            Self::Replace => 3,
        }
    }

    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Get => "get",
            Self::Fill => "fill",
            Self::Invalidate => "invalidate",
            Self::Replace => "replace",
        }
    }
}

impl Outcome {
    pub(crate) const ALL: [Self; 6] = [
        Self::Hit,
        Self::Miss,
        Self::Acked,
        Self::Refused,
        Self::Error,
        Self::Mismatched,
    ];

    pub(crate) const fn index(self) -> usize {
        match self {
            Self::Hit => 0,
            Self::Miss => 1,
            Self::Acked => 2,
            Self::Refused => 3,
            Self::Error => 4,
            Self::Mismatched => 5,
        }
    }

    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Hit => "hit",
            Self::Miss => "miss",
            Self::Acked => "acked",
            Self::Refused => "refused",
            Self::Error => "error",
            Self::Mismatched => "mismatched",
        }
    }
}

/// For gets that a [`Local`] reports from `draining`, `hit` counts `Outcome::Hit` and `other` counts all other outcomes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Drained {
    pub(crate) hit: u64,
    pub(crate) other: u64,
}

impl Drained {
    fn count(&mut self, outcome: Outcome) {
        let counted = match outcome {
            Outcome::Hit => &mut self.hit,
            _ => &mut self.other,
        };
        *counted = counted.saturating_add(1);
    }
}

/// `Written` counts payload write commands the volume submitted and members those commands carried.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Written {
    pub(crate) commands: u64,
    pub(crate) members: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Class {
    pub(crate) metadata: usize,
    pub(crate) body: usize,
}

impl Class {
    pub(crate) fn staged(&self) -> usize {
        self.metadata.saturating_add(self.body)
    }
}

/// Each record counts the bytes one fill stages. `overstaged` returns the largest count if `slots` fills of that size in flight would exceed `STAGED_LIMIT`.
pub(crate) fn overstaged(slots: usize, records: impl Iterator<Item = usize>) -> Option<usize> {
    let largest = records.max().unwrap_or(0);
    (slots.saturating_mul(largest) > STAGED_LIMIT).then_some(largest)
}

const _: () = {
    let mut at = 0;
    while at < Op::ALL.len() {
        assert!(Op::ALL[at].index() == at);
        at += 1;
    }
    let mut at = 0;
    while at < Outcome::ALL.len() {
        assert!(Outcome::ALL[at].index() == at);
        at += 1;
    }
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Request {
    pub(crate) op: Op,
    pub(crate) key: u64,
    pub(crate) version: u64,
    pub(crate) class: usize,
}

/// If `start` returns `None`, the same instance reports completion through `settle` with the original `id`. Implementations perform device work in `poll`.
pub(crate) trait Ops {
    /// When `COMPOSED` is `true`, the timed loop calls `maintain` after `settle` each turn and uses the clock reading after the final `maintain` as its end time. In this mode, if a fill returns `Refused` during the filling phase and `until_us` is `None`, the loop retries that fill after the next poll and that turn's `maintain` call.
    const COMPOSED: bool = false;

    /// Callers can prepare a fill body before timing `start`.
    fn prepare(&mut self, _request: Request) {}

    fn start(&mut self, id: u64, request: Request) -> Option<Outcome>;

    fn poll(&mut self) {}

    /// The timed loop calls `found` between `poll` and `settle` and counts the turn as busy where `found` returns `true`.
    fn found(&self) -> bool {
        false
    }

    fn failed(&self) -> Option<String> {
        None
    }

    fn settle(&mut self, ended: &mut Vec<(u64, Outcome)>);

    fn maintain(&mut self) {}

    #[cfg(test)]
    fn step(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        self.poll();
        self.settle(ended);
    }
}

pub(crate) fn key_bytes(key: u64) -> [u8; 32] {
    let mut bytes = [0u8; 32];
    bytes[..8].copy_from_slice(b"cell-key");
    bytes[24..].copy_from_slice(&key.to_be_bytes());
    bytes
}

/// The pattern's bytes: a function of the seed, the key, the version and the length alone, drawn from SplitMix64.
#[cfg(test)]
pub(crate) fn content(seed: u64, key: u64, version: u64, len: usize) -> Vec<u8> {
    let bytes = Vec::with_capacity(len.next_multiple_of(8));
    filled(bytes, Pattern::new(seed, key, version), len)
}

pub(super) fn try_content(seed: u64, key: u64, version: u64, len: usize) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    (bytes.try_reserve_exact(len.checked_next_multiple_of(8)?)).ok()?;
    Some(filled(bytes, Pattern::new(seed, key, version), len))
}

fn filled(mut bytes: Vec<u8>, pattern: Pattern, len: usize) -> Vec<u8> {
    let mut stream = pattern.stream;
    while bytes.len() < len {
        bytes.extend_from_slice(&stream.next_u64().to_le_bytes());
    }
    bytes.truncate(len);
    bytes
}

pub(crate) struct Pattern {
    stream: SplitMix64,
    /// `word[used..]` holds the unread pattern bytes of a word already drawn from `stream`. At `used == 8`, `stream` supplies the next word.
    word: [u8; 8],
    used: usize,
}

impl Pattern {
    pub(crate) fn new(seed: u64, key: u64, version: u64) -> Self {
        let first = SplitMix64::new(seed).next_u64();
        let second = SplitMix64::new(first ^ key).next_u64();
        Self {
            stream: SplitMix64::new(SplitMix64::new(second ^ version).next_u64()),
            word: [0; 8],
            used: 8,
        }
    }

    /// `matches` compares `bytes` with the pattern's next bytes without allocating and consumes exactly `bytes.len()` pattern bytes even on a mismatch. For any split, the whole object's result equals the logical AND of the successive pieces' results.
    pub(crate) fn matches(&mut self, bytes: &[u8]) -> bool {
        let take = (self.word.len() - self.used).min(bytes.len());
        let (head, rest) = bytes.split_at(take);
        let mut equal = head == &self.word[self.used..self.used + take];
        self.used += take;
        debug_assert!(rest.is_empty() || self.used == self.word.len());
        let (words, tail) = rest.as_chunks::<8>();
        let mut different = 0;
        for word in words {
            different |= u64::from_le_bytes(*word) ^ self.stream.next_u64();
        }
        equal &= different == 0;
        if !tail.is_empty() {
            self.word = self.stream.next_u64().to_le_bytes();
            self.used = tail.len();
            equal &= tail == &self.word[..self.used];
        }
        equal
    }
}

pub(crate) fn budget() -> WorkBudget {
    WorkBudget::new(1 << 20)
}

struct Filling<'s, 'a> {
    id: u64,
    fill: WritableFill<'s, 'a, TestPlatform>,
    bytes: Vec<u8>,
    taken: usize,
}

enum Stage {
    Pending,
    Failed,
    Revoked,
    Ready,
}

impl<'s, 'a> Filling<'s, 'a> {
    fn stage<D: crate::storage::Disk>(&mut self, volume: &mut RigVolume<'s, 'a, D>) -> Stage {
        let progress = self.fill.progress(volume);
        if progress.failed {
            return Stage::Failed;
        }
        if progress.is_ready() {
            return Stage::Ready;
        }
        if progress.submitted_units < progress.len_units {
            let mut io = WorkBudget::with_io(0, usize::MAX, usize::MAX);
            match (self.fill).receive(volume, &self.bytes[self.taken..], &mut io) {
                Ok(count) => self.taken += count,
                Err(
                    ReceiveError::PoolExhausted
                    | ReceiveError::TableFull
                    | ReceiveError::Bootstrapping
                    | ReceiveError::Budget(_),
                ) => {}
                Err(ReceiveError::Revoked) => return Stage::Revoked,
                Err(_) => return Stage::Failed,
            }
        }
        Stage::Pending
    }
}

struct Prepared {
    request: Request,
    ready: bool,
    body: Option<Vec<u8>>,
}

struct Reading {
    id: u64,
    key: u64,
    op: ReadOp,
    class: Class,
    seen: usize,
    pattern: Option<(u64, Pattern)>,
    matched: bool,
    /// `ahead` counts the grants the read still wants: the read-ahead grants of its get, and one for each grant behind a chunk that merged into a kept grant, up to the plan's read-ahead.
    ahead: u8,
    kept: Vec<u8>,
}

impl Reading {
    /// A result other than `Ok(Grant::Added)` or `Ok(Grant::Exhausted)` defers the remaining read-ahead demand to the next `grant` call.
    fn grant<D: crate::storage::Disk>(&mut self, volume: &mut RigVolume<'_, '_, D>) {
        while self.ahead > 0 {
            self.ahead = match volume.grant_read(self.op) {
                Ok(Grant::Added) => self.ahead - 1,
                Ok(Grant::Exhausted) => 0,
                _ => break,
            };
        }
    }
}

/// [`Ops`] over an open volume. A tenure that opened warm removes the owner file, synced, before its first fill or invalidation starts; a fill or an invalidation is acknowledged once its call returned and the journal settled while the volume is live and its metadata is open, and once the volume is lost, its readiness leaves `Live` or the metadata ends, each pending fill and invalidation reads `Error`. A get is a hit only on `Done { Complete }` with the pattern's bytes under the verified key. A `Done` of any status behind a chunk that differs from the pattern, or behind more bytes than the requested class holds, reads `Mismatched`, as does a `Done { Complete }` with another key, version, split or length. Every other `Done` reads `Error`. `start` passes a get to `Volume::read` and asks for up to `read_ahead` grants in the same call.
pub(crate) struct Local<'t, 's, 'a, R: Rig<'a>, C: Counts = Plain> {
    rig: &'t mut R,
    storage: &'s Storage<TestPlatform>,
    volume: &'t mut RigVolume<'s, 'a, R::Disk>,
    marks: &'t mut Marks,
    reader: Registration<'s, TestPlatform>,
    seed: u64,
    pub(super) classes: &'t [Class],
    fills: Vec<Filling<'s, 'a>>,
    reads: Vec<Reading>,
    /// `draining` holds the id, the read and the judged outcome of each get whose `Done` arrived while `Volume::read_drained` returned false for its read. `deliver` moves a get from `draining` to `ended` when `Volume::read_drained` returns true for its read.
    draining: Vec<(u64, ReadOp, Outcome)>,
    drained: Drained,
    begun: Written,
    settling: Vec<u64>,
    events: Vec<ReadEvent<'a>>,
    departed: bool,
    staged: usize,
    pub(super) staged_limit: usize,
    prepared: Option<Prepared>,
    /// With `keep_hits`, each read retains its bytes for `verified` while the bytes seen stay within the requested
    /// class's record length; exceeding that length discards the entire retained buffer. With `keep_hits`, `get` panics if another get is reading or draining.
    ///
    /// A completed read whose key matches the requested key sets `verified.bytes` to an empty buffer if its metadata length or body length differs from the requested class's.
    pub(crate) keep_hits: bool,
    /// With `keep_hits`, a read's `Done` sets `verified` to `Some` for a complete read under the requested key and to `None` for every other end. The caller takes `verified` after the `settle` that reports that get: in the `Done` turn, or in a later turn for a get that drains. `verified` is one slot and holds the bytes of one get in flight.
    pub(crate) verified: Option<Verified>,
    counts: C,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cause {
    LookupContended,
    LookupLeaseLimit,
    LookupRetainLimit,
    ReadPoolExhausted,
    ReadOpsExhausted,
    Staged,
    BeginBudgetExhausted,
    BeginContended,
    BeginInProgress,
    BeginFillSlotsFull,
    Admission,
    ReserveBudgetExhausted,
    ReserveContended,
    ReserveObjectSlotsFull,
    ReservePayloadFull,
    ReserveCleanReserve,
    ReserveIndexFull,
    ReserveRetiredPressure,
    ReserveLeaseLimit,
    InvalidateBudgetExhausted,
    InvalidateContended,
    PublishIndexFull,
    PublishContended,
    PublishBudgetExhausted,
    Revoked,
}

impl Cause {
    pub(crate) const LABELS: [&'static str; 25] = [
        "lookup Contended",
        "lookup LeaseLimit",
        "lookup RetainLimit",
        "read PoolExhausted",
        "read OpsExhausted",
        "staged",
        "begin BudgetExhausted",
        "begin Contended",
        "begin InProgress",
        "begin FillSlotsFull",
        "admission",
        "reserve BudgetExhausted",
        "reserve Contended",
        "reserve ObjectSlotsFull",
        "reserve PayloadFull",
        "reserve CleanReserve",
        "reserve IndexFull",
        "reserve RetiredPressure",
        "reserve LeaseLimit",
        "invalidate BudgetExhausted",
        "invalidate Contended",
        "publish IndexFull",
        "publish Contended",
        "publish BudgetExhausted",
        "revoked",
    ];
}

const _: () = assert!(Cause::Revoked as usize + 1 == Cause::LABELS.len());

const MAINTAINED: [&str; 8] = [
    "open",
    "closed",
    "NotLive",
    "NotConfigured",
    "BudgetExhausted",
    "Contended",
    "Poisoned",
    "Close",
];

const KEPT_MAX: usize = 64;

pub(crate) trait Counts {
    const COUNTED: bool;

    fn issued(&mut self, _op: Op) {}

    fn refused(&mut self, _cause: Cause) {}

    fn history(&mut self) {}

    fn absent(&mut self) {}

    fn maintained(&mut self, _result: usize) {}

    fn keep(&mut self, _request: Request, _body: Vec<u8>) {}

    fn kept(&mut self, _request: &Request) -> Option<Vec<u8>> {
        None
    }

    fn began(&mut self, _id: u64, _key: u64, _version: Option<u64>) {}

    /// `ended` removes the pending write for `id`, if present. On `Outcome::Acked`, it sets the key's floor to the recorded version if that version exceeds 1; otherwise it clears the floor.
    fn ended(&mut self, _id: u64, _outcome: Outcome) {}

    fn missed(&mut self, _key: u64) {}

    fn reads(&mut self, _id: u64, _key: u64) {}

    fn floor(&mut self, _id: u64) -> Option<u64> {
        None
    }

    fn tally(&self, _evicted: u64) -> Option<Tally> {
        None
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Plain;

impl Counts for Plain {
    const COUNTED: bool = false;
}

#[derive(Debug, Default)]
pub(crate) struct Counted {
    issued: [u64; Op::ALL.len()],
    refused: [u64; Cause::LABELS.len()],
    history: u64,
    absent: u64,
    maintained: [u64; MAINTAINED.len()],
    evicted: u64,
    kept: Vec<(Request, Vec<u8>)>,
    kept_bytes: usize,
    /// `writes` stores `(id, key, version)` for each in-flight write. Fills and replacements carry `Some(version)`; invalidations carry `None`.
    writes: Vec<(u64, u64, Option<u64>)>,
    /// `replaced` maps a key to its floor: the version of the key's last acknowledged write, where that version is above 1. An acknowledged write at version 1, an acknowledged invalidation and a get that misses remove the key.
    replaced: BTreeMap<u64, u64>,
    /// `floors` holds the id of each get in flight whose key had a floor at the get's start, with that floor.
    floors: Vec<(u64, u64)>,
}

impl Counts for Counted {
    const COUNTED: bool = true;

    fn issued(&mut self, op: Op) {
        let count = &mut self.issued[op.index()];
        *count = count.saturating_add(1);
    }

    fn refused(&mut self, cause: Cause) {
        let count = &mut self.refused[cause as usize];
        *count = count.saturating_add(1);
    }

    fn history(&mut self) {
        self.history = self.history.saturating_add(1);
    }

    fn absent(&mut self) {
        self.absent = self.absent.saturating_add(1);
    }

    fn maintained(&mut self, result: usize) {
        let count = &mut self.maintained[result];
        *count = count.saturating_add(1);
    }

    fn keep(&mut self, request: Request, body: Vec<u8>) {
        if body.len() > STAGED_LIMIT {
            return;
        }
        while !self.kept.is_empty()
            && (self.kept.len() == KEPT_MAX || self.kept_bytes + body.len() > STAGED_LIMIT)
        {
            let (_, oldest) = self.kept.remove(0);
            self.kept_bytes -= oldest.len();
        }
        self.kept_bytes += body.len();
        self.kept.push((request, body));
    }

    fn kept(&mut self, request: &Request) -> Option<Vec<u8>> {
        let at = self.kept.iter().position(|(held, _)| held == request)?;
        let (_, body) = self.kept.remove(at);
        self.kept_bytes -= body.len();
        Some(body)
    }

    fn began(&mut self, id: u64, key: u64, version: Option<u64>) {
        self.writes.push((id, key, version));
    }

    fn ended(&mut self, id: u64, outcome: Outcome) {
        let Some(at) = self.writes.iter().position(|&(write, ..)| write == id) else {
            return;
        };
        let (_, key, version) = self.writes.swap_remove(at);
        if outcome == Outcome::Acked {
            match version.filter(|&version| version > 1) {
                Some(version) => drop(self.replaced.insert(key, version)),
                None => drop(self.replaced.remove(&key)),
            }
        }
    }

    fn missed(&mut self, key: u64) {
        self.replaced.remove(&key);
    }

    fn reads(&mut self, id: u64, key: u64) {
        if let Some(&floor) = self.replaced.get(&key) {
            self.floors.push((id, floor));
        }
    }

    fn floor(&mut self, id: u64) -> Option<u64> {
        let at = self.floors.iter().position(|&(get, _)| get == id)?;
        Some(self.floors.swap_remove(at).1)
    }

    fn tally(&self, evicted: u64) -> Option<Tally> {
        fn stated<'c>(
            labels: &'c [&'static str],
            counts: &'c [u64],
        ) -> impl Iterator<Item = (&'static str, u64)> + 'c {
            let listed = labels.iter().copied().zip(counts.iter().copied());
            listed.filter(|&(_, count)| count > 0)
        }
        Some(Tally {
            issued: self.issued,
            refused: stated(&Cause::LABELS, &self.refused)
                .map(|(label, count)| (label.to_owned(), count))
                .collect(),
            history: self.history,
            absent: self.absent,
            maintained: stated(&MAINTAINED, &self.maintained).collect(),
            evicted: evicted.saturating_sub(self.evicted),
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Tally {
    pub(crate) issued: [u64; Op::ALL.len()],
    pub(crate) refused: BTreeMap<String, u64>,
    pub(crate) history: u64,
    pub(crate) absent: u64,
    pub(crate) maintained: BTreeMap<&'static str, u64>,
    pub(crate) evicted: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Verified {
    pub(crate) version: u64,
    pub(crate) bytes: Vec<u8>,
}

impl<'t, 's, 'a, R: Rig<'a>> Local<'t, 's, 'a, R> {
    pub(crate) fn new(
        rig: &'t mut R,
        tenure: &'t mut Tenure<'s, 'a, R::Disk>,
        seed: u64,
        classes: &'t [Class],
    ) -> Option<Self> {
        Self::built(rig, tenure, seed, classes, Plain)
    }
}

impl<'t, 's, 'a, R: Rig<'a>> Local<'t, 's, 'a, R, Counted> {
    pub(crate) fn counted(
        rig: &'t mut R,
        tenure: &'t mut Tenure<'s, 'a, R::Disk>,
        seed: u64,
        classes: &'t [Class],
    ) -> Option<Self> {
        let counts = Counted {
            evicted: tenure.volume().storage().maintain_totals().evicted,
            ..Counted::default()
        };
        Self::built(rig, tenure, seed, classes, counts)
    }

    #[cfg(test)]
    pub(super) fn bodies_kept(&self) -> usize {
        self.counts.kept.len()
    }

    #[cfg(test)]
    pub(super) fn acknowledge(&mut self, id: u64, key: u64, version: u64) {
        self.counts.began(id, key, Some(version));
        self.counts.ended(id, Outcome::Acked);
    }
}

impl<'t, 's, 'a, R: Rig<'a>, C: Counts> Local<'t, 's, 'a, R, C> {
    fn built(
        rig: &'t mut R,
        tenure: &'t mut Tenure<'s, 'a, R::Disk>,
        seed: u64,
        classes: &'t [Class],
        counts: C,
    ) -> Option<Self> {
        let storage = tenure.volume().storage();
        let fits = |class: &Class| {
            let decision = storage.decide_admission(Some(class.metadata), Some(class.body));
            class.staged() > 0 && !matches!(decision, Decision::Ineligible(_))
        };
        classes.iter().all(fits).then_some(())?;
        let reader = storage.register().ok()?;
        let (volume, marks) = tenure.parts();
        let (commands, members) = super::binding::payload_written(&volume.report());
        let begun = Written { commands, members };
        Some(Self {
            rig,
            storage,
            volume,
            marks,
            reader,
            seed,
            classes,
            fills: Vec::new(),
            reads: Vec::new(),
            draining: Vec::new(),
            drained: Drained::default(),
            begun,
            settling: Vec::new(),
            events: Vec::with_capacity(16),
            departed: true,
            staged: 0,
            staged_limit: STAGED_LIMIT,
            prepared: None,
            keep_hits: false,
            verified: None,
            counts,
        })
    }

    pub(crate) fn tally(&self) -> Option<Tally> {
        match C::COUNTED {
            true => (self.counts).tally(self.storage.maintain_totals().evicted),
            false => None,
        }
    }

    fn refused(&mut self, cause: Cause) -> Outcome {
        self.counts.refused(cause);
        Outcome::Refused
    }

    fn history(&mut self) -> Outcome {
        self.counts.history();
        Outcome::Refused
    }

    fn revoked(&mut self) -> Outcome {
        match C::COUNTED {
            true => self.refused(Cause::Revoked),
            false => Outcome::Error,
        }
    }

    fn reclaim(&mut self) {
        if self.departed {
            let served = (self.storage).service_fills(ShardIndex(0), TRIES, &mut budget());
            self.departed = !served.is_ok_and(|report| !report.budget_exhausted);
        }
    }

    #[cfg(test)]
    pub(super) fn report(&self) -> crate::storage::VolumeReport {
        self.volume.report()
    }

    #[cfg(test)]
    pub(super) fn domain(&self) -> Option<crate::storage::DomainReport> {
        self.storage.domain_report()
    }

    #[cfg(test)]
    pub(super) fn prepared(&self) -> Option<(Request, bool, Option<usize>)> {
        let prepared = self.prepared.as_ref()?;
        let body = prepared.body.as_ref().map(Vec::len);
        Some((prepared.request, prepared.ready, body))
    }

    #[cfg(test)]
    pub(super) fn write_prepared(&mut self, request: Request, body: Option<Vec<u8>>) {
        self.prepared = Some(Prepared {
            request,
            ready: true,
            body,
        });
    }

    pub(crate) fn in_flight(&self) -> usize {
        self.fills.len() + self.reads.len() + self.draining.len() + self.settling.len()
    }

    pub(crate) fn drained(&self) -> Drained {
        self.drained
    }

    pub(crate) fn written(&self) -> Written {
        let (commands, members) = super::binding::payload_written(&self.volume.report());
        Written {
            commands: commands.saturating_sub(self.begun.commands),
            members: members.saturating_sub(self.begun.members),
        }
    }

    fn retire(&mut self) -> bool {
        self.marks.retire().is_ok()
    }

    /// With `keep_hits`, `get` panics if another get is reading or draining: `verified` holds one get's bytes from its read's `Done` until the `settle` that reports it.
    fn get(&mut self, id: u64, key: u64, class: Class) -> Option<Outcome> {
        assert!(
            !self.keep_hits || (self.reads.is_empty() && self.draining.is_empty()),
            "a get starts under `keep_hits` while another get reads or drains"
        );
        let lease = match self.reader.lookup(&key_bytes(key), TRIES, &mut budget()) {
            Ok(lease) => lease,
            Err(LookupError::Missing | LookupError::Expired) => {
                self.counts.missed(key);
                return Some(Outcome::Miss);
            }
            Err(LookupError::Contended) => return Some(self.refused(Cause::LookupContended)),
            Err(LookupError::LeaseLimit) => return Some(self.refused(Cause::LookupLeaseLimit)),
            Err(LookupError::RetainLimit) => return Some(self.refused(Cause::LookupRetainLimit)),
            Err(_) => return Some(Outcome::Error),
        };
        match self.volume.read(lease, u64::MAX) {
            Ok(op) => {
                self.reads.push(Reading {
                    id,
                    key,
                    op,
                    class,
                    seen: 0,
                    pattern: None,
                    matched: true,
                    ahead: self.storage.read_ahead,
                    kept: Vec::new(),
                });
                self.counts.reads(id, key);
                if let Some(reading) = self.reads.last_mut() {
                    reading.grant(self.volume);
                }
                None
            }
            Err(refused) => Some(match refused.refusal {
                ReadRefusal::PoolExhausted => self.refused(Cause::ReadPoolExhausted),
                ReadRefusal::OpsExhausted => self.refused(Cause::ReadOpsExhausted),
                other => unread(other),
            }),
        }
    }

    fn fill(
        &mut self,
        id: u64,
        request: Request,
        (class, bytes): (Class, Vec<u8>),
    ) -> Option<Outcome> {
        let Request { key, version, .. } = request;
        if self.staged.saturating_add(class.staged()) > self.staged_limit {
            self.counts.keep(request, bytes);
            return Some(self.refused(Cause::Staged));
        }
        self.reclaim();
        let attempt = match (self.storage).begin_fill(
            &key_bytes(key),
            CacheVersion(version),
            TRIES,
            &mut budget(),
        ) {
            Ok(attempt) => attempt,
            Err(error) => {
                let cause = match error {
                    BeginError::BudgetExhausted => Cause::BeginBudgetExhausted,
                    BeginError::Contended => Cause::BeginContended,
                    BeginError::InProgress => Cause::BeginInProgress,
                    BeginError::FillSlotsFull => Cause::BeginFillSlotsFull,
                    _ => return Some(Outcome::Error),
                };
                self.counts.keep(request, bytes);
                return Some(self.refused(cause));
            }
        };
        let (metadata, body) = (Some(class.metadata), Some(class.body));
        let Decision::Admit(admitted) = self.storage.decide_admission(metadata, body) else {
            self.departed = true;
            self.counts.keep(request, bytes);
            return Some(self.refused(Cause::Admission));
        };
        let reserved = attempt.reserve_storage(admitted, metadata, body, TRIES, &mut budget());
        self.departed |= reserved.is_err();
        match reserved {
            Ok(fill) => {
                self.staged += bytes.len();
                self.counts.began(id, key, Some(version));
                self.fills.push(Filling {
                    id,
                    fill,
                    bytes,
                    taken: 0,
                });
                None
            }
            Err(error) => {
                let cause = match error {
                    FillReserveError::BudgetExhausted => Cause::ReserveBudgetExhausted,
                    FillReserveError::Contended => Cause::ReserveContended,
                    FillReserveError::ObjectSlotsFull => Cause::ReserveObjectSlotsFull,
                    FillReserveError::PayloadFull => Cause::ReservePayloadFull,
                    FillReserveError::CleanReserve => Cause::ReserveCleanReserve,
                    FillReserveError::IndexFull => Cause::ReserveIndexFull,
                    FillReserveError::RetiredPressure => Cause::ReserveRetiredPressure,
                    FillReserveError::LeaseLimit => Cause::ReserveLeaseLimit,
                    _ => return Some(Outcome::Error),
                };
                self.counts.keep(request, bytes);
                Some(self.refused(cause))
            }
        }
    }

    fn invalidate(&mut self, id: u64, key: u64) -> Option<Outcome> {
        match self
            .storage
            .invalidate(&key_bytes(key), TRIES, &mut budget())
        {
            Ok(invalidation) => {
                if C::COUNTED && invalidation.removed.is_none() {
                    self.counts.absent();
                }
            }
            Err(InvalidateError::History) => return Some(self.history()),
            Err(InvalidateError::BudgetExhausted) => {
                return Some(self.refused(Cause::InvalidateBudgetExhausted));
            }
            Err(InvalidateError::Contended) => {
                return Some(self.refused(Cause::InvalidateContended));
            }
            Err(_) => return Some(Outcome::Error),
        }
        self.marks.feed += 1;
        match self.storage.advance_coverage(self.marks.feed) {
            Ok(_) => {
                self.counts.began(id, key, None);
                self.settling.push(id);
                None
            }
            Err(_) => Some(Outcome::Error),
        }
    }

    /// `advance` stages pending fills in start order so older fills submit writes first. `Vec::remove` preserves that order among the remaining fills.
    fn advance(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        let mut at = 0;
        while at < self.fills.len() {
            let stage = self.fills[at].stage(self.volume);
            if matches!(stage, Stage::Pending) {
                at += 1;
                continue;
            }
            let Filling {
                id, fill, bytes, ..
            } = self.fills.remove(at);
            self.staged -= bytes.len();
            drop(bytes);
            self.departed = true;
            match stage {
                Stage::Failed => {
                    ended.push((id, Outcome::Error));
                    continue;
                }
                Stage::Revoked => {
                    ended.push((id, self.revoked()));
                    continue;
                }
                Stage::Pending | Stage::Ready => {}
            }
            match fill.publish(self.volume, u64::MAX, TRIES, &mut budget()) {
                Ok(lease) => {
                    drop(lease);
                    self.settling.push(id);
                }
                Err(FillPublishError::History) => ended.push((id, self.history())),
                Err(FillPublishError::Superseded) => ended.push((id, self.revoked())),
                Err(FillPublishError::IndexFull) => {
                    ended.push((id, self.refused(Cause::PublishIndexFull)));
                }
                Err(FillPublishError::Contended) => {
                    ended.push((id, self.refused(Cause::PublishContended)));
                }
                Err(FillPublishError::BudgetExhausted) => {
                    ended.push((id, self.refused(Cause::PublishBudgetExhausted)));
                }
                Err(_) => ended.push((id, Outcome::Error)),
            }
        }
    }

    fn deliver(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        let (seed, keep) = (self.seed, self.keep_hits);
        let mut events = std::mem::take(&mut self.events);
        let (volume, counted) = (&*self.volume, &mut self.drained);
        self.draining.retain(|&(id, op, outcome)| {
            let drained = volume.read_drained(op);
            if drained {
                ended.push((id, outcome));
                counted.count(outcome);
            }
            !drained
        });
        for event in events.drain(..) {
            match event {
                ReadEvent::Chunk {
                    op, info, chunk, ..
                } => {
                    let mut reading = self.reads.iter_mut().find(|reading| reading.op == op);
                    if let Some(reading) = reading.as_deref_mut() {
                        let version = info.identity().version;
                        let (_, pattern) = (reading.pattern).get_or_insert_with(|| {
                            (version, Pattern::new(seed, reading.key, version))
                        });
                        reading.matched &= pattern.matches(chunk.bytes());
                        reading.seen += chunk.bytes().len();
                        if keep {
                            if reading.seen > reading.class.staged() {
                                reading.kept = Vec::new();
                            } else {
                                reading.kept.extend_from_slice(chunk.bytes());
                            }
                        }
                    }
                    // A kept grant admits one command however many grants merged into it.
                    let granted = self.volume.grant_read(op);
                    if let (Ok(Grant::Merged), Some(reading)) = (granted, reading) {
                        reading.ahead =
                            (reading.ahead.saturating_add(1)).min(self.storage.read_ahead);
                    }
                }
                ReadEvent::Done { op, info, status } => {
                    let Some(at) = self.reads.iter().position(|reading| reading.op == op) else {
                        continue;
                    };
                    let mut reading = self.reads.swap_remove(at);
                    let floor = self.counts.floor(reading.id);
                    let outcome = judge(&reading, info, status, floor);
                    if keep {
                        let read = info.filter(|info| {
                            status == ReadStatus::Complete
                                && info.identity().key == key_bytes(reading.key)
                        });
                        let Class { metadata, body } = reading.class;
                        self.verified = read.map(|info| {
                            let split = (info.metadata_len() as usize, info.body_len() as usize);
                            Verified {
                                version: info.identity().version,
                                bytes: match split == (metadata, body) {
                                    true => std::mem::take(&mut reading.kept),
                                    false => Vec::new(),
                                },
                            }
                        });
                    }
                    if self.volume.read_drained(op) {
                        ended.push((reading.id, outcome));
                    } else {
                        self.draining.push((reading.id, op, outcome));
                    }
                }
            }
        }
        for reading in &mut self.reads {
            reading.grant(self.volume);
        }
        self.events = events;
    }
}

/// `judge` returns `Mismatched` regardless of `status` when a handed-off chunk differs from the pattern or `reading.seen` exceeds `reading.class.staged()`. Otherwise, `info == None` or `status != ReadStatus::Complete` yields `Error`. When `reading.pattern` is `Some`, a `Hit` requires `identity.version` to match the pattern version.
/// When `floor` is `Some`, a `Hit` requires `identity.version` to be at least `floor`.
fn judge(
    reading: &Reading,
    info: Option<VerifiedReadInfo>,
    status: ReadStatus,
    floor: Option<u64>,
) -> Outcome {
    let Class { metadata, body } = reading.class;
    let length = reading.class.staged();
    if !reading.matched || reading.seen > length {
        return Outcome::Mismatched;
    }
    let Some(info) = info.filter(|_| status == ReadStatus::Complete) else {
        return Outcome::Error;
    };
    let identity = info.identity();
    let version =
        (reading.pattern.as_ref()).is_none_or(|(version, _)| *version == identity.version);
    let version = version && floor.is_none_or(|floor| identity.version >= floor);
    let split = (info.metadata_len() as usize, info.body_len() as usize) == (metadata, body);
    let whole = split && reading.seen == length;
    if identity.key == key_bytes(reading.key) && version && whole {
        Outcome::Hit
    } else {
        Outcome::Mismatched
    }
}

fn journaled(storage: &Storage<TestPlatform>) -> Option<bool> {
    let capture = super::binding::membership(storage).ok()?;
    Some(capture.suffix.is_open())
}

pub(super) fn unread(refusal: ReadRefusal) -> Outcome {
    match refusal {
        ReadRefusal::PoolExhausted | ReadRefusal::OpsExhausted => Outcome::Refused,
        _ => Outcome::Error,
    }
}

pub(super) fn settled(live: bool, journal: bool, metadata: MetadataOutcome) -> Option<Outcome> {
    match (live, journal, metadata) {
        (false, ..) => Some(Outcome::Error),
        (true, false, _) => None,
        (true, true, MetadataOutcome::Open) => Some(Outcome::Acked),
        (true, true, _) => Some(Outcome::Error),
    }
}

impl<'a, R: Rig<'a>, C: Counts> Ops for Local<'_, '_, 'a, R, C> {
    const COMPOSED: bool = C::COUNTED;

    fn prepare(&mut self, request: Request) {
        self.prepared = None;
        let class = self.classes.get(request.class);
        let mut prepared = Prepared {
            request,
            ready: class.is_some(),
            body: None,
        };
        if matches!(request.op, Op::Fill | Op::Replace)
            && let Some(class) = class
            && self.staged.saturating_add(class.staged()) <= self.staged_limit
        {
            let kept = self.counts.kept(&request);
            prepared.body = kept
                .or_else(|| try_content(self.seed, request.key, request.version, class.staged()));
            prepared.ready = prepared.body.is_some();
        }
        if prepared.ready && request.op != Op::Get && !self.retire() {
            prepared = Prepared {
                request,
                ready: false,
                body: None,
            };
        }
        self.prepared = Some(prepared);
    }

    fn start(&mut self, id: u64, request: Request) -> Option<Outcome> {
        self.counts.issued(request.op);
        if (self.prepared.as_ref()).is_none_or(|prepared| prepared.request != request) {
            self.prepare(request);
        }
        let prepared = self.prepared.take();
        let Some(&class) = self.classes.get(request.class) else {
            return Some(Outcome::Error);
        };
        let Some(Prepared { ready, body, .. }) = prepared else {
            return Some(Outcome::Error);
        };
        if !ready || !(request.op == Op::Get || self.marks.retired()) {
            return Some(Outcome::Error);
        }
        match (request.op, body) {
            (Op::Get, _) => self.get(id, request.key, class),
            (Op::Fill | Op::Replace, None) => Some(self.refused(Cause::Staged)),
            (Op::Fill | Op::Replace, Some(bytes)) => self.fill(id, request, (class, bytes)),
            (Op::Invalidate, _) => self.invalidate(id, request.key),
        }
    }

    fn poll(&mut self) {
        self.rig.step(self.volume, &mut self.events);
    }

    fn found(&self) -> bool {
        !self.events.is_empty()
    }

    fn failed(&self) -> Option<String> {
        self.rig.read_failure()
    }

    fn settle(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        self.deliver(ended);
        self.advance(ended);
        if !C::COUNTED {
            self.reclaim();
            let _ = self.storage.certify(&mut budget());
            let _ = self.storage.service(&mut budget());
        }
        let journaled = match self.settling.is_empty() {
            true => Some(false),
            false => journaled(self.storage),
        };
        if let Some(journaled) = journaled {
            let live =
                !journaled && !self.volume.is_lost() && self.volume.readiness() == Readiness::Live;
            let journal = self.volume.journal_settled();
            let outcome = settled(live, journal, self.volume.metadata_outcome());
            if let Some(outcome) = outcome {
                debug_assert!(self.settling.is_empty() || self.marks.retired());
                ended.extend(self.settling.drain(..).map(|id| (id, outcome)));
            }
        }
        if C::COUNTED {
            for &(id, outcome) in ended.iter() {
                self.counts.ended(id, outcome);
            }
        }
    }

    fn maintain(&mut self) {
        if C::COUNTED {
            let result = match self.storage.maintain(&mut budget()) {
                Ok(Maintained::Open(_)) => 0,
                Ok(Maintained::Closed(_)) => 1,
                Err(MaintainError::NotLive) => 2,
                Err(MaintainError::NotConfigured) => 3,
                Err(MaintainError::BudgetExhausted) => 4,
                Err(MaintainError::Contended) => 5,
                Err(MaintainError::Poisoned) => 6,
                Err(MaintainError::Close(_)) => 7,
            };
            self.counts.maintained(result);
        }
    }
}
