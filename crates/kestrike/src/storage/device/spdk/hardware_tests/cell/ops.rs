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
pub(crate) struct Local<'t, 's, 'a, R: Rig<'a>> {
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
    tally: Option<Tally>,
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
        let storage = tenure.volume().storage();
        let fits = |class: &Class| {
            let decision = storage.decide_admission(Some(class.metadata), Some(class.body));
            class.staged() > 0 && !matches!(decision, Decision::Ineligible(_))
        };
        classes.iter().all(fits).then_some(())?;
        let reader = storage.register().ok()?;
        let tally = tenure.composed().then(|| Tally {
            evicted: storage.maintain_totals().evicted,
            ..Tally::default()
        });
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
            tally,
        })
    }

    pub(crate) fn composed(&mut self) -> Option<Composed<'_, 't, 's, 'a, R>> {
        self.tally.is_some().then_some(Composed(self))
    }

    pub(crate) fn tally(&self) -> Option<Tally> {
        self.tally.clone().map(|tally| {
            let evicted = self.storage.maintain_totals().evicted;
            Tally {
                evicted: evicted.saturating_sub(tally.evicted),
                ..tally
            }
        })
    }

    fn refused(&mut self, cause: std::fmt::Arguments<'_>) -> Outcome {
        if let Some(tally) = &mut self.tally {
            let count = tally.refused.entry(cause.to_string()).or_default();
            *count = count.saturating_add(1);
        }
        Outcome::Refused
    }

    fn history(&mut self) -> Outcome {
        if let Some(tally) = &mut self.tally {
            tally.history = tally.history.saturating_add(1);
        }
        Outcome::Refused
    }

    fn revoked(&mut self) -> Outcome {
        match self.tally {
            Some(_) => self.refused(format_args!("revoked")),
            None => Outcome::Error,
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
            Err(LookupError::Missing | LookupError::Expired) => return Some(Outcome::Miss),
            Err(
                error @ (LookupError::Contended
                | LookupError::LeaseLimit
                | LookupError::RetainLimit),
            ) => return Some(self.refused(format_args!("lookup {error:?}"))),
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
                if let Some(reading) = self.reads.last_mut() {
                    reading.grant(self.volume);
                }
                None
            }
            Err(refused) => Some(match unread(refused.refusal) {
                Outcome::Refused => self.refused(format_args!("read {:?}", refused.refusal)),
                outcome => outcome,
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
            return Some(self.refused(format_args!("staged")));
        }
        self.reclaim();
        let attempt = match (self.storage).begin_fill(
            &key_bytes(key),
            CacheVersion(version),
            TRIES,
            &mut budget(),
        ) {
            Ok(attempt) => attempt,
            Err(
                error @ (BeginError::BudgetExhausted
                | BeginError::Contended
                | BeginError::InProgress
                | BeginError::FillSlotsFull),
            ) => return Some(self.refused(format_args!("begin {error:?}"))),
            Err(_) => return Some(Outcome::Error),
        };
        let (metadata, body) = (Some(class.metadata), Some(class.body));
        let Decision::Admit(admitted) = self.storage.decide_admission(metadata, body) else {
            self.departed = true;
            return Some(self.refused(format_args!("admission")));
        };
        let reserved = attempt.reserve_storage(admitted, metadata, body, TRIES, &mut budget());
        self.departed |= reserved.is_err();
        match reserved {
            Ok(fill) => {
                self.staged += bytes.len();
                self.fills.push(Filling {
                    id,
                    fill,
                    bytes,
                    taken: 0,
                });
                None
            }
            Err(
                error @ (FillReserveError::BudgetExhausted
                | FillReserveError::Contended
                | FillReserveError::ObjectSlotsFull
                | FillReserveError::PayloadFull
                | FillReserveError::CleanReserve
                | FillReserveError::IndexFull
                | FillReserveError::RetiredPressure
                | FillReserveError::LeaseLimit),
            ) => Some(self.refused(format_args!("reserve {error:?}"))),
            Err(_) => Some(Outcome::Error),
        }
    }

    fn invalidate(&mut self, id: u64, key: u64) -> Option<Outcome> {
        match self
            .storage
            .invalidate(&key_bytes(key), TRIES, &mut budget())
        {
            Ok(invalidation) => {
                if let (None, Some(tally)) = (invalidation.removed, &mut self.tally) {
                    tally.absent = tally.absent.saturating_add(1);
                }
            }
            Err(InvalidateError::History) => return Some(self.history()),
            Err(error @ (InvalidateError::BudgetExhausted | InvalidateError::Contended)) => {
                return Some(self.refused(format_args!("invalidate {error:?}")));
            }
            Err(_) => return Some(Outcome::Error),
        }
        self.marks.feed += 1;
        match self.storage.advance_coverage(self.marks.feed) {
            Ok(_) => {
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
                Err(
                    error @ (FillPublishError::IndexFull
                    | FillPublishError::Contended
                    | FillPublishError::BudgetExhausted),
                ) => ended.push((id, self.refused(format_args!("publish {error:?}")))),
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
                    let outcome = judge(&reading, info, status);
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
fn judge(reading: &Reading, info: Option<VerifiedReadInfo>, status: ReadStatus) -> Outcome {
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

impl<'a, R: Rig<'a>> Ops for Local<'_, '_, 'a, R> {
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
            prepared.body = try_content(self.seed, request.key, request.version, class.staged());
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
            (Op::Fill | Op::Replace, None) => Some(self.refused(format_args!("staged"))),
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
        self.reclaim();
        let _ = self.storage.certify(&mut budget());
        let _ = self.storage.service(&mut budget());
        let journaled = match self.settling.is_empty() {
            true => Some(false),
            false => journaled(self.storage),
        };
        let Some(journaled) = journaled else {
            return;
        };
        let live =
            !journaled && !self.volume.is_lost() && self.volume.readiness() == Readiness::Live;
        let journal = self.volume.journal_settled();
        let outcome = settled(live, journal, self.volume.metadata_outcome());
        if let Some(outcome) = outcome {
            debug_assert!(self.settling.is_empty() || self.marks.retired());
            ended.extend(self.settling.drain(..).map(|id| (id, outcome)));
        }
    }
}

pub(crate) struct Composed<'l, 't, 's, 'a, R: Rig<'a>>(&'l mut Local<'t, 's, 'a, R>);

impl<'a, R: Rig<'a>> Ops for Composed<'_, '_, '_, 'a, R> {
    const COMPOSED: bool = true;

    fn prepare(&mut self, request: Request) {
        self.0.prepare(request);
    }

    fn start(&mut self, id: u64, request: Request) -> Option<Outcome> {
        if let Some(tally) = &mut self.0.tally {
            let count = &mut tally.issued[request.op.index()];
            *count = count.saturating_add(1);
        }
        self.0.start(id, request)
    }

    fn poll(&mut self) {
        self.0.poll();
    }

    fn found(&self) -> bool {
        self.0.found()
    }

    fn failed(&self) -> Option<String> {
        self.0.failed()
    }

    fn settle(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        self.0.settle(ended);
    }

    fn maintain(&mut self) {
        let word = match self.0.storage.maintain(&mut budget()) {
            Ok(Maintained::Open(_)) => "open",
            Ok(Maintained::Closed(_)) => "closed",
            Err(MaintainError::NotLive) => "NotLive",
            Err(MaintainError::NotConfigured) => "NotConfigured",
            Err(MaintainError::BudgetExhausted) => "BudgetExhausted",
            Err(MaintainError::Contended) => "Contended",
            Err(MaintainError::Poisoned) => "Poisoned",
            Err(MaintainError::Close(_)) => "Close",
        };
        if let Some(tally) = &mut self.0.tally {
            let count = tally.maintained.entry(word).or_default();
            *count = count.saturating_add(1);
        }
    }
}
