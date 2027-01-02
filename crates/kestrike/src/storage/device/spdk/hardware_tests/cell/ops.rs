//! The three operations of the owner seam (fill, invalidate, read) and their implementation over an open volume.

use super::arrival::{Arrival, Buffers, Lent};
use super::binding::Journal;
use super::journal::Refused;
use std::collections::VecDeque;

use super::owner::{Marks, Tenure};
use crate::index::ShardIndex;
use crate::storage::seeded::SplitMix64;
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_cycle::{Rig, RigVolume};
use crate::storage::{
    Admitted, BeginError, BufferArena, CacheVersion, Decision, FillAttempt, FillPublishError,
    FillReserveError, Grant, InvalidateError, LookupError, MetadataOutcome, ReadEvent, ReadOp,
    ReadRefusal, ReadStatus, Readiness, ReceiveError, Registration, Storage, VerifiedReadInfo,
    WorkBudget, WritableFill,
};

pub(crate) const TRIES: usize = 2;
pub(crate) const SHARDS: usize = 1;
pub(crate) const STAGED_LIMIT: usize = 1 << 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Op {
    Get,
    Fill,
    Invalidate,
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
    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Get => "get",
            Self::Fill => "fill",
            Self::Invalidate => "invalidate",
        }
    }
}

impl Outcome {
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

/// `Work` holds running totals of the owner's work on fills. The timed loop compares two of them for equality.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Work {
    pub(crate) writes_submitted: u64,
    pub(crate) writes_done: u64,
    pub(crate) writes_failed: u64,
    pub(crate) metadata_submitted: u64,
    pub(crate) metadata_done: u64,
    pub(crate) metadata_failed: u64,
    /// `taken` counts bytes accepted by fills, including bytes whose resulting write the volume refuses.
    pub(crate) taken: u64,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Request {
    pub(crate) op: Op,
    pub(crate) key: u64,
    pub(crate) version: u64,
    pub(crate) class: usize,
}

/// If `start` returns `None`, the same instance reports completion through `settle` with the original `id`. Implementations perform device work in `poll`.
pub(crate) trait Ops {
    /// Callers can prepare a fill body before timing `start`.
    fn prepare(&mut self, _request: Request) {}

    fn start(&mut self, id: u64, request: Request) -> Option<Outcome>;

    /// The instant at which operation `id` begins, which `start` accepted at the caller's reading `at_us`: that reading, unless the implementation states a later one.
    fn begins(&mut self, _id: u64, at_us: u64) -> u64 {
        at_us
    }

    /// Takes the caller's reading ahead of a turn's `poll`.
    fn turn(&mut self, _at_us: u64) {}

    fn poll(&mut self) {}

    /// The timed loop calls `found` between `poll` and `settle` and counts the turn as busy where `found` returns `true`.
    fn found(&self) -> bool {
        false
    }

    /// In the load, the timed loop calls `work` ahead of `poll` and behind `settle` and counts the turn as busy where the two differ. A wrapper returns the wrapped operations' value.
    fn work(&self) -> Work {
        Work::default()
    }

    fn failed(&self) -> Option<String> {
        None
    }

    fn ended(&self) -> Option<String> {
        None
    }

    fn settle(&mut self, ended: &mut Vec<(u64, Outcome)>);

    /// `tend` runs pending stages and leaves their outcomes for the next `settle`.
    fn tend(&mut self) {}

    /// `begins_more` reports whether the turn may start another fill after starting `begun` fills.
    fn begins_more(&self, _begun: usize) -> bool {
        true
    }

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

pub(crate) const BLOCK: usize = 64;
pub(crate) const BLOCKS: usize = 8192;
pub(crate) const RUN_BYTES: usize = 1 << 31;
pub(crate) const STEP: usize = 8192;
pub(crate) const VERSIONS: u64 = 4;
pub(crate) const WHOLE_IN: u64 = 64;
const POOL_DRAW: u64 = 0x706f_6f6c_0000_0003;
const WHOLE_DRAW: u64 = 0x7768_6f6c_6500_0004;

pub(crate) struct Pool {
    seed: u64,
    heads: Vec<u8>,
    rests: Vec<u8>,
    longest: usize,
    starts: usize,
    stride: usize,
    /// With an arrival set, a fill takes its body in the arrival's fragments.
    pub(crate) arrival: Option<Arrival>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Slice {
    head: usize,
    rest: usize,
    len: usize,
    first: usize,
    tail: usize,
    lent: bool,
}

fn drawn(stream: &mut SplitMix64, len: usize) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    (bytes.try_reserve_exact(len.checked_next_multiple_of(8)?)).ok()?;
    while bytes.len() < len {
        bytes.extend_from_slice(&stream.next_u64().to_le_bytes());
    }
    bytes.truncate(len);
    Some(bytes)
}

fn coprime(mut left: usize, mut right: usize) -> bool {
    while right != 0 {
        (left, right) = (right, left % right);
    }
    left == 1
}

impl Pool {
    pub(crate) fn bytes(longest: usize, run: usize) -> Option<usize> {
        let rests = run.checked_add(longest.saturating_sub(BLOCK))?;
        rests.checked_add(BLOCKS * BLOCK)
    }

    pub(crate) fn drawn(seed: u64, longest: usize, run: usize) -> Option<Self> {
        let starts = run / STEP;
        if starts == 0 || !run.is_multiple_of(BLOCKS * BLOCK) {
            return None;
        }
        let apart = longest.div_ceil(STEP).max(1);
        let stride =
            (apart..=apart.checked_add(starts)?).find(|&stride| coprime(stride, starts))?;
        let rests = run.checked_add(longest.saturating_sub(BLOCK))?;
        let mut stream = SplitMix64::new(SplitMix64::new(seed ^ POOL_DRAW).next_u64());
        let heads = drawn(&mut stream, BLOCKS * BLOCK)?;
        let rests = drawn(&mut stream, rests)?;
        Some(Self {
            seed,
            heads,
            rests,
            longest,
            starts,
            stride: stride % starts,
            arrival: None,
        })
    }

    /// The bytes every slice's rest lies in.
    pub(crate) fn run(&self) -> &[u8] {
        &self.rests
    }

    fn arriving(&self) -> Option<(&Self, &Arrival)> {
        Some((self, self.arrival.as_ref()?))
    }

    pub(crate) fn run_bytes(&self) -> u64 {
        (self.starts * STEP) as u64
    }

    pub(crate) fn slice(&self, key: u64, version: u64, len: usize) -> Option<Slice> {
        if len > self.longest {
            return None;
        }
        let (starts, turned) = (self.starts as u64, version % VERSIONS);
        let turn = (key / starts).wrapping_add(key).wrapping_mul(VERSIONS);
        let block = turn.wrapping_add(turned) % BLOCKS as u64;
        let along = u128::from(key % starts) * self.stride as u128;
        let start = (along + u128::from(turned * (starts / VERSIONS))) % u128::from(starts);
        let rest = start as usize * STEP;
        let Some(arrival) = &self.arrival else {
            return Some(Slice {
                head: block as usize * BLOCK,
                rest,
                len,
                first: BLOCK,
                tail: 0,
                lent: false,
            });
        };
        let (parts, places) = arrival.cut(len)?;
        Some(Slice {
            head: block as usize % places * STEP,
            rest,
            len,
            first: parts.first(),
            tail: parts.tail(),
            lent: true,
        })
    }

    #[cfg(test)]
    pub(crate) fn held(&self) -> (&[u8], &[u8]) {
        (&self.heads, &self.rests)
    }

    pub(crate) fn whole(&self, id: u64) -> bool {
        SplitMix64::new(self.seed ^ WHOLE_DRAW ^ id)
            .next_u64()
            .is_multiple_of(WHOLE_IN)
    }
}

impl Slice {
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    /// The byte of the pool's run at which the slice's rest starts.
    pub(crate) fn start(&self) -> usize {
        self.rest
    }

    pub(crate) fn place(&self) -> usize {
        self.head / STEP
    }

    fn lent_piece<'p>(&self, pool: &'p Pool, at: usize) -> &'p [u8] {
        let (first, tail) = (self.first, self.len - self.tail);
        if at < first {
            &pool.rests[self.head + at..self.head + first]
        } else if at < tail {
            &pool.rests[self.rest + (at - first)..self.rest + (tail - first)]
        } else if at < self.len {
            let end = self.head + STEP;
            &pool.rests[end - (self.len - at)..end]
        } else {
            &[]
        }
    }

    fn lent_equal(&self, pool: &Pool, mut at: usize, mut bytes: &[u8]) -> bool {
        let mut equal = true;
        while !bytes.is_empty() {
            let piece = self.lent_piece(pool, at);
            let len = piece.len().min(bytes.len());
            if len == 0 {
                return false;
            }
            equal &= bytes[..len] == piece[..len];
            (at, bytes) = (at + len, &bytes[len..]);
        }
        equal
    }

    pub(crate) fn piece<'p>(&self, pool: &'p Pool, at: usize) -> &'p [u8] {
        if self.lent {
            return self.lent_piece(pool, at);
        }
        let head = self.len.min(BLOCK);
        if at < head {
            &pool.heads[self.head + at..self.head + head]
        } else if at < self.len {
            &pool.rests[self.rest + (at - BLOCK)..self.rest + (self.len - BLOCK)]
        } else {
            &[]
        }
    }

    fn equal(&self, pool: &Pool, at: usize, bytes: &[u8]) -> bool {
        if self.lent {
            return self.lent_equal(pool, at, bytes);
        }
        let head = self.len.min(BLOCK);
        let (first, rest) = bytes.split_at(head.saturating_sub(at).min(bytes.len()));
        let from = self.head + at.min(head);
        let mut equal = first == &pool.heads[from..from + first.len()];
        if !rest.is_empty() {
            let from = self.rest + (at + first.len() - BLOCK);
            equal &= rest == &pool.rests[from..from + rest.len()];
        }
        equal
    }

    #[cfg(test)]
    pub(crate) fn matches(&self, pool: &Pool, at: usize, bytes: &[u8], whole: bool) -> bool {
        self.compared(pool, at, bytes, whole).0
    }

    pub(crate) fn reads(&self, at: usize, len: usize, whole: bool) -> bool {
        let head = self.len.min(BLOCK);
        let tail = self.len.saturating_sub(BLOCK).max(head);
        let end = at.saturating_add(len);
        len > 0 && end <= self.len && (whole || at < head || end > tail)
    }

    pub(crate) fn compared(
        &self,
        pool: &Pool,
        at: usize,
        bytes: &[u8],
        whole: bool,
    ) -> (bool, usize) {
        let Some(end) = (at.checked_add(bytes.len())).filter(|&end| end <= self.len) else {
            return (false, 0);
        };
        if whole {
            return (self.equal(pool, at, bytes), bytes.len());
        }
        let head = self.len.min(BLOCK);
        let tail = self.len.saturating_sub(BLOCK).max(head);
        let (mut equal, mut read) = (true, 0);
        if at < head {
            let first = &bytes[..(head - at).min(bytes.len())];
            equal &= self.equal(pool, at, first);
            read += first.len();
        }
        if end > tail {
            let from = tail.max(at);
            let last = &bytes[from - at..];
            equal &= self.equal(pool, from, last);
            read += last.len();
        }
        (equal, read)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Compare {
    Whole,
    Edges,
}

impl Compare {
    pub(crate) const VARIABLE: &'static str = "COMPARE";
    pub(crate) const RULE: &'static str = "whole or edges";

    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Whole => "whole",
            Self::Edges => "edges",
        }
    }

    pub(crate) fn named(var: &dyn Fn(&str) -> Option<std::ffi::OsString>) -> Result<Self, String> {
        use super::inputs::Reader;
        match Reader(var).set(Self::VARIABLE)?.as_deref() {
            None | Some("whole") => Ok(Self::Whole),
            Some("edges") => Ok(Self::Edges),
            Some(other) => Err(Reader::refused(Self::VARIABLE, other, Self::RULE)),
        }
    }
}

pub(crate) enum Body {
    Drawn(Vec<u8>),
    Pooled(Slice),
}

impl Body {
    pub(crate) fn len(&self) -> usize {
        match self {
            Self::Drawn(bytes) => bytes.len(),
            Self::Pooled(slice) => slice.len(),
        }
    }

    fn piece<'b>(&'b self, pool: Option<&'b Pool>, at: usize) -> &'b [u8] {
        match (self, pool) {
            (Self::Drawn(bytes), _) => &bytes[at.min(bytes.len())..],
            (Self::Pooled(slice), Some(pool)) => slice.piece(pool, at),
            (Self::Pooled(_), None) => &[],
        }
    }
}

enum Check {
    Drawn(Pattern),
    Pooled(Option<Slice>),
}

pub(crate) fn budget() -> WorkBudget {
    WorkBudget::new(1 << 20)
}

struct Filling<'s, 'a> {
    id: u64,
    request: Request,
    /// The fill's zero-based start index.
    order: u64,
    fill: WritableFill<'s, 'a, TestPlatform>,
    body: Body,
    taken: usize,
    arrived: Option<usize>,
}

enum Stage {
    Pending,
    /// An unfailed fill enters `Waiting` with zero outstanding commands and units left to submit.
    Waiting,
    Failed,
    Ready,
    Wrong,
}

const LOOKS: u32 = 3;

#[cfg(test)]
thread_local! {
    /// The count of [`Filling::stage`] calls on this thread with `sends` set.
    pub(super) static STAGINGS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

impl<'s, 'a> Filling<'s, 'a> {
    fn stage<D: crate::storage::Disk>(
        &mut self,
        volume: &mut RigVolume<'s, 'a, D>,
        pool: Option<&Pool>,
        sends: bool,
    ) -> Stage {
        #[cfg(test)]
        STAGINGS.set(STAGINGS.get() + u64::from(sends));
        let progress = self.fill.progress(volume);
        if progress.failed {
            return Stage::Failed;
        }
        if progress.is_ready() {
            return Stage::Ready;
        }
        if sends && progress.submitted_units < progress.len_units {
            let mut io = WorkBudget::with_io(0, usize::MAX, usize::MAX);
            let sent = loop {
                let piece = self.body.piece(pool, self.taken);
                match (self.fill).receive(volume, piece, &mut io) {
                    Ok(count) => {
                        self.taken += count;
                        if count < piece.len() || count == 0 || self.taken >= self.body.len() {
                            break self.taken >= self.body.len() && !self.fill.submit_refused();
                        }
                    }
                    Err(
                        ReceiveError::PoolExhausted
                        | ReceiveError::TableFull
                        | ReceiveError::Bootstrapping
                        | ReceiveError::Budget(_),
                    ) => break false,
                    Err(_) => return Stage::Failed,
                }
            };
            super::holds::staged(self.id, || self.fill.progress(volume));
            if !sent {
                let staged = self.fill.progress(volume);
                if !staged.failed
                    && staged.outstanding_commands == 0
                    && staged.submitted_units < staged.len_units
                {
                    return Stage::Waiting;
                }
            }
        }
        Stage::Pending
    }
}

struct Prepared {
    request: Request,
    ready: bool,
    body: Option<Body>,
}

/// What the start of a fill met where it did not begin: the call and its error. `Kept` is a claim that found no free run under the plan's turn and keeps its attempt for [`Local::claim`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unbegun {
    Staged,
    Begin(BeginError),
    Admission,
    Reserve(FillReserveError),
    Kept(FillReserveError),
}

impl Unbegun {
    #[cfg(test)]
    pub(crate) fn cause(&self) -> String {
        match self {
            Self::Staged => "staged".to_owned(),
            Self::Begin(error) => format!("begin {}", super::owner::variant(error)),
            Self::Admission => "admission".to_owned(),
            Self::Reserve(error) | Self::Kept(error) => {
                format!("reserve {}", super::owner::variant(error))
            }
        }
    }
}

/// What [`Local::claim`] found for a kept claim: its fill began, its claim still waits behind the error, or the storage ended it with the error.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Claimed {
    Begun,
    Waits(FillReserveError),
    Ended(FillReserveError),
}

/// `marked` records that the claim's last refusal was `PayloadFull`, the one refusal the pool's run bound can prove again.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the composed measure's turn reads a kept claim, and the test executable alone holds that measure"
    )
)]
struct Claiming<'s> {
    id: u64,
    request: Request,
    attempt: FillAttempt<'s, TestPlatform>,
    admitted: Admitted,
    class: Class,
    body: Body,
    arrived: Option<usize>,
    marked: bool,
}

/// The outcome of a fill whose reservation the storage refused under `error`. The match names every cause, so a
/// cause added to the type stops the build here until its outcome is chosen.
pub(crate) fn unreserved(error: FillReserveError) -> Outcome {
    match error {
        FillReserveError::BudgetExhausted
        | FillReserveError::Contended
        | FillReserveError::ObjectSlotsFull
        | FillReserveError::PayloadFull
        | FillReserveError::CleanReserve
        | FillReserveError::IndexFull
        | FillReserveError::RetiredPressure
        | FillReserveError::LeaseLimit
        | FillReserveError::Bootstrapping => Outcome::Refused,
        // Neither cause of the suffix log reaches this function: a storage-level fill is not asked whether the log
        // can take its record, and a fill of the cell that finds the log short finds it at its publication. The
        // arm maps both to `Error` for the composed measure's gate for fresh fills, which tells the two outcomes
        // apart: it lets a fill that ends `Refused` pass and cuts its run at one that ends `Error`, and a fresh
        // span whose log is short would pass that gate under `Refused`.
        FillReserveError::HistoryUnready | FillReserveError::HistoryFull => Outcome::Error,
        FillReserveError::Withdrawn
        | FillReserveError::TornDown
        | FillReserveError::Layout(_)
        | FillReserveError::Closed
        | FillReserveError::WritesFailed
        | FillReserveError::Superseded
        | FillReserveError::Corrupt => Outcome::Error,
    }
}

struct Reading {
    id: u64,
    key: u64,
    op: ReadOp,
    class: Class,
    seen: usize,
    /// `first` holds the `info` of the read's first chunk and the compare made for that chunk's version.
    first: Option<(VerifiedReadInfo, Check)>,
    /// `asked` holds the get's version under `holds_version`.
    asked: Option<u64>,
    whole: bool,
    matched: bool,
    /// `labeled` stays true while every chunk has the requested key and the first chunk's `info`, and its range starts at `reading.seen`, spans its bytes, and ends within `info.payload_len()`.
    labeled: bool,
    /// `ahead` counts the grants the read still wants: the read-ahead grants of its get, and one for each grant behind a chunk that merged into a kept grant, up to the plan's read-ahead.
    ahead: u8,
    kept: Vec<u8>,
}

impl Reading {
    /// After the first chunk, `Done` must carry that chunk's `info`; `relabeled` treats `None` as a mismatch.
    fn relabeled(&self, info: Option<VerifiedReadInfo>) -> bool {
        let first = self.first.as_ref().map(|(first, _)| *first);
        first.is_some_and(|first| info != Some(first))
    }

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

/// Journal coverage of (`key`, `versions`) gates entry into `settling`; only entries with `removed == true` count toward `settling_records`.
struct Covering {
    id: u64,
    key: [u8; 32],
    versions: (u64, u64),
    removed: bool,
}

/// [`Ops`] over an open volume. A tenure that opened warm removes the owner file, synced, before its first fill or invalidation starts; a fill or an invalidation is acknowledged once its call returned and the journal settled while the volume is live and its metadata is open, and once the volume is lost, its readiness leaves `Live` or the metadata ends, each pending fill and invalidation reads `Error`. A get is a hit only on `Done { Complete }` with the pattern's bytes under the verified key. Whether the read completes or fails, its `Done` reads `Mismatched` if a delivered chunk differs from the pattern, carries a key other than the get's key, carries an `info` other than the first chunk's `info`, or states a range that does not start at the count of bytes delivered before it, end its own length further on, and end within the payload length of its own `info`. More delivered bytes than the requested class holds, or a `Done` behind a chunk that does not carry the first chunk's `info`, read `Mismatched` as well. A `Done { Complete }` also reads `Mismatched` if its key differs from the get's key, its version differs from the get's version under `holds_version`, or its metadata length, body length or delivered byte count differs from the requested class's. Every other `Done` reads `Error`. `start` passes a get to `Volume::read` and asks for up to `read_ahead` grants in the same call.
pub(crate) struct Local<'t, 's, 'a, R: Rig<'a>> {
    rig: &'t mut R,
    storage: &'s Storage<TestPlatform>,
    volume: &'t mut RigVolume<'s, 'a, R::Disk>,
    marks: &'t mut Marks,
    reader: Registration<'s, TestPlatform>,
    seed: u64,
    pub(super) classes: &'t [Class],
    fills: Vec<Filling<'s, 'a>>,
    waiting: VecDeque<Filling<'s, 'a>>,
    started: u64,
    reads: Vec<Reading>,
    /// `draining` holds the id, the read and the judged outcome of each get whose `Done` arrived while `Volume::read_drained` returned false for its read. `deliver` moves a get from `draining` to `ended` when `Volume::read_drained` returns true for its read.
    draining: Vec<(u64, ReadOp, Outcome)>,
    drained: Drained,
    begun: Written,
    settling: Vec<u64>,
    events: Vec<ReadEvent<'a>>,
    departed: bool,
    staged: usize,
    taken: u64,
    pub(super) staged_limit: usize,
    prepared: Option<Prepared>,
    /// With `keep_hits`, each read retains its bytes for `verified` while the bytes seen stay within the requested
    /// class's record length; exceeding that length discards the entire retained buffer. With `keep_hits`, `get` panics if another get is reading or draining.
    ///
    /// A completed read whose key matches the requested key sets `verified.bytes` to an empty buffer if its metadata length or body length differs from the requested class's.
    pub(crate) keep_hits: bool,
    /// With `keep_hits`, a read's `Done` sets `verified` to `Some` for a complete read under the requested key and to `None` for every other end. The caller takes `verified` after the `settle` that reports that get: in the `Done` turn, or in a later turn for a get that drains. `verified` is one slot and holds the bytes of one get in flight.
    pub(crate) verified: Option<Verified>,
    pub(crate) versions: Option<Vec<(u64, u64)>>,
    /// With `holds_version`, a hit at another version than its get's reads `Mismatched`.
    pub(crate) holds_version: bool,
    /// With a pool set, a fill takes its body from the pool and a get's compare reads the pool's object: the first and last `BLOCK` bytes of every get, and every byte of a get that [`Pool::whole`] selects.
    pub(crate) pool: Option<&'t Pool>,
    pub(crate) timed: bool,
    compared: Compared,
    pub(crate) journal: Option<&'t mut Journal>,
    pub(crate) again: bool,
    offered: Vec<(u64, Request)>,
    /// Where set, each fill by its id, and an invalidation by none, that the journal declined since the last take, with the cause.
    #[cfg(test)]
    pub(crate) declines: Option<Vec<(Option<u64>, Refused)>>,
    ended: Option<String>,
    settling_bytes: u64,
    settling_records: u64,
    revoked: Vec<u64>,
    covering: Vec<Covering>,
    /// Under `planned` the caller's one maintenance call a turn makes the fill service, the certification and the slot service, so a fill's start and `settle` make none, and a claim that finds no free run keeps its attempt for [`Local::claim`], as the owner's does. A claim that starts while another waits queues behind it with no try of its own.
    pub(crate) planned: bool,
    /// The kept claims, in the order their waits began.
    claims: Vec<Claiming<'s>>,
    /// What the last fill that `start` did not begin met.
    pub(crate) unbegun: Option<Unbegun>,
    lent: Option<Buffers<'a>>,
    waited: u64,
    owed: bool,
    early: Vec<(u64, Outcome)>,
    /// `tended` consumes the activity flag set by a request start or a nonempty `ended` list in `settle`.
    busy: bool,
    read_us: Option<u64>,
    logged_us: u64,
    passed: u32,
    #[cfg(test)]
    pub(crate) late: Option<Vec<(u64, Unbegun)>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Compared {
    pub(crate) bytes: u64,
    pub(crate) ns: Option<u64>,
}

fn clock_ns() -> Option<u64> {
    crate::storage::os::clock_ticks(libc::CLOCK_MONOTONIC)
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
        let (volume, marks) = tenure.parts();
        let (commands, members) = super::binding::payload_written(&volume.report());
        let begun = Written { commands, members };
        let events = Vec::with_capacity(super::binding::events(volume));
        Some(Self {
            rig,
            storage,
            volume,
            marks,
            reader,
            seed,
            classes,
            fills: Vec::new(),
            waiting: VecDeque::new(),
            started: 0,
            reads: Vec::new(),
            draining: Vec::new(),
            drained: Drained::default(),
            begun,
            settling: Vec::new(),
            events,
            departed: true,
            staged: 0,
            taken: 0,
            staged_limit: STAGED_LIMIT,
            prepared: None,
            keep_hits: false,
            verified: None,
            versions: None,
            holds_version: false,
            pool: None,
            timed: false,
            compared: Compared {
                bytes: 0,
                ns: Some(0),
            },
            journal: None,
            again: false,
            offered: Vec::new(),
            #[cfg(test)]
            declines: None,
            ended: None,
            settling_bytes: 0,
            settling_records: 0,
            revoked: Vec::new(),
            covering: Vec::new(),
            planned: false,
            claims: Vec::new(),
            unbegun: None,
            lent: None,
            waited: 0,
            owed: true,
            early: Vec::new(),
            busy: false,
            read_us: None,
            logged_us: 0,
            passed: 0,
            #[cfg(test)]
            late: None,
        })
    }

    pub(crate) fn lay(
        &mut self,
        arena: &'a BufferArena<TestPlatform>,
        recovery: Option<crate::storage::CpuSet>,
    ) -> Result<(), String> {
        if let Some((pool, arrival)) = self.pool.and_then(Pool::arriving) {
            self.lent = Some(arrival.lay(pool, arena, recovery)?);
            self.waited = self.volume.counters().lends_checked;
        }
        Ok(())
    }

    pub(crate) fn waited(&self) -> u64 {
        (self.volume.counters().lends_checked).saturating_sub(self.waited)
    }

    fn reclaim(&mut self) {
        if self.departed && !self.planned {
            let served = (self.storage).service_fills(ShardIndex(0), TRIES, &mut budget());
            self.departed = !served.is_ok_and(|report| !report.budget_exhausted);
        }
    }

    #[cfg(test)]
    pub(super) fn report(&self) -> crate::storage::VolumeReport {
        self.volume.report()
    }

    #[cfg(test)]
    pub(super) fn lent(&mut self) -> &mut Buffers<'a> {
        self.lent.as_mut().expect("the fragment buffers")
    }

    #[cfg(test)]
    pub(super) fn prepared(&self) -> Option<(Request, bool, Option<usize>)> {
        let prepared = self.prepared.as_ref()?;
        let body = prepared.body.as_ref().map(Body::len);
        Some((prepared.request, prepared.ready, body))
    }

    #[cfg(test)]
    pub(super) fn prepared_pooled(&self) -> bool {
        let body = self
            .prepared
            .as_ref()
            .and_then(|prepared| prepared.body.as_ref());
        matches!(body, Some(Body::Pooled(_)))
    }

    #[cfg(test)]
    pub(super) fn write_prepared(&mut self, request: Request, body: Option<Vec<u8>>) {
        self.prepared = Some(Prepared {
            request,
            ready: true,
            body: body.map(Body::Drawn),
        });
    }

    pub(crate) fn in_flight(&self) -> usize {
        let begun = self.fills.len() + self.waiting.len() + self.reads.len() + self.draining.len();
        let waiting = self.settling.len() + self.covering.len() + self.claims.len();
        begun + waiting
    }

    pub(crate) fn drained(&self) -> Drained {
        self.drained
    }

    pub(crate) fn compared(&self) -> Compared {
        self.compared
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
    fn get(&mut self, id: u64, request: Request, class: Class) -> Option<Outcome> {
        let Request { key, version, .. } = request;

        assert!(
            !self.keep_hits || (self.reads.is_empty() && self.draining.is_empty()),
            "a get starts under `keep_hits` while another get reads or drains"
        );
        let lease = match self.reader.lookup(&key_bytes(key), TRIES, &mut budget()) {
            Ok(lease) => lease,
            Err(LookupError::Missing | LookupError::Expired) => return Some(Outcome::Miss),
            Err(LookupError::Contended | LookupError::LeaseLimit | LookupError::RetainLimit) => {
                return Some(Outcome::Refused);
            }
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
                    first: None,
                    asked: self.holds_version.then_some(version),
                    whole: self.pool.is_some_and(|pool| pool.whole(id)),
                    matched: true,
                    labeled: true,
                    ahead: self.storage.read_ahead,
                    kept: Vec::new(),
                });
                if let Some(reading) = self.reads.last_mut() {
                    reading.grant(self.volume);
                }
                None
            }
            Err(refused) => Some(unread(refused.refusal)),
        }
    }

    fn fill(
        &mut self,
        id: u64,
        request: Request,
        (class, content, arrived): (Class, Body, Option<usize>),
    ) -> Option<Outcome> {
        let Request { key, version, .. } = request;
        if self.staged.saturating_add(class.staged()) > self.staged_limit {
            self.unbegun = Some(Unbegun::Staged);
            return Some(Outcome::Refused);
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
                self.unbegun = Some(Unbegun::Begin(error));
                return Some(match error {
                    BeginError::BudgetExhausted
                    | BeginError::Contended
                    | BeginError::InProgress
                    | BeginError::FillSlotsFull => Outcome::Refused,
                    _ => Outcome::Error,
                });
            }
        };
        let (metadata, body) = (Some(class.metadata), Some(class.body));
        let Decision::Admit(admitted) = self.storage.decide_admission(metadata, body) else {
            self.departed = true;
            self.unbegun = Some(Unbegun::Admission);
            return Some(Outcome::Refused);
        };
        let reserved = match self.claims.is_empty() {
            true => {
                super::binding::claim(attempt, admitted, (metadata, body), TRIES, &mut budget())
            }
            false => Err((FillReserveError::PayloadFull, Some(attempt))),
        };
        self.departed |= reserved.is_err();
        let (error, attempt) = match reserved {
            Ok(fill) => {
                self.began(id, request, fill, (content, arrived));
                return None;
            }
            Err(refused) => refused,
        };
        let waits = matches!(
            error,
            FillReserveError::PayloadFull | FillReserveError::CleanReserve
        );
        self.unbegun = Some(Unbegun::Reserve(error));
        if let Some(attempt) = attempt.filter(|_| self.planned && waits) {
            self.unbegun = Some(Unbegun::Kept(error));
            self.claims.push(Claiming {
                id,
                request,
                attempt,
                admitted,
                class,
                body: content,
                arrived,
                marked: error == FillReserveError::PayloadFull,
            });
        }
        Some(unreserved(error))
    }

    /// `began` takes a fill whose claim holds its run into flight.
    fn began(
        &mut self,
        id: u64,
        request: Request,
        fill: WritableFill<'s, 'a, TestPlatform>,
        (body, arrived): (Body, Option<usize>),
    ) {
        self.staged += body.len();
        if let Some(journal) = self.journal.as_deref_mut() {
            journal.staged(body.len() as u64);
        }
        let filling = Filling {
            id,
            request,
            order: self.started,
            fill,
            body,
            taken: 0,
            arrived,
        };
        self.started += 1;
        match arrived {
            Some(_) => self.fills.push(filling),
            None => self.waiting.push_back(filling),
        }
    }

    /// `claim` asks the storage again for the run of the kept claim `id`, and returns `None` where no claim is kept under `id`. A claim whose last refusal was `PayloadFull` asks nothing while the pool's run bound proves that no free run holds it.
    #[cfg(test)]
    pub(crate) fn claim(&mut self, id: u64) -> Option<Claimed> {
        let at = self.claims.iter().position(|claim| claim.id == id)?;
        let proven = |claim: &Claiming<'s>| {
            claim.marked && super::binding::proves_no_run(self.storage, &claim.admitted)
        };
        if proven(&self.claims[at]) {
            return Some(Claimed::Waits(FillReserveError::PayloadFull));
        }
        let Claiming {
            request,
            attempt,
            admitted,
            class,
            body,
            arrived,
            ..
        } = self.claims.remove(at);
        let lengths = (Some(class.metadata), Some(class.body));
        match super::binding::claim(attempt, admitted, lengths, TRIES, &mut budget()) {
            Ok(fill) => {
                self.began(id, request, fill, (body, arrived));
                Some(Claimed::Begun)
            }
            Err((error, Some(attempt))) => {
                let marked = error == FillReserveError::PayloadFull;
                self.claims.insert(
                    at,
                    Claiming {
                        id,
                        request,
                        attempt,
                        admitted,
                        class,
                        body,
                        arrived,
                        marked,
                    },
                );
                Some(Claimed::Waits(error))
            }
            Err((error, None)) => {
                self.unarrived(arrived);
                self.departed = true;
                Some(Claimed::Ended(error))
            }
        }
    }

    #[cfg(test)]
    pub(super) fn waiting(&self) -> usize {
        self.claims.len()
    }

    #[cfg(test)]
    fn unarrived(&self, arrived: Option<usize>) {
        if let (Some((_, arrival)), Some(slot)) = (self.pool.and_then(Pool::arriving), arrived) {
            arrival.dropped(slot);
        }
    }

    /// `unclaim` drops the claim kept under `id` with its attempt.
    #[cfg(test)]
    pub(crate) fn unclaim(&mut self, id: u64) {
        let claims = std::mem::take(&mut self.claims);
        let (dropped, kept): (Vec<_>, Vec<_>) =
            claims.into_iter().partition(|claim| claim.id == id);
        self.claims = kept;
        for claim in dropped {
            self.unarrived(claim.arrived);
        }
        self.departed = true;
    }

    /// With a journal, an invalidation waits for a coverage-page commit before settlement. For a removal, the coverage includes the requested version, the version the resident held and every version between them.
    fn invalidate(&mut self, id: u64, key: u64, version: u64) -> Option<Outcome> {
        let held = std::cell::Cell::new(None);
        // Journal coverage uses the first observed version as the resident endpoint only when the invalidation removes a resident.
        let reads = |read: CacheVersion| {
            held.set(held.get().or(Some(read.0)));
            false
        };
        let invalidated =
            (self.storage).invalidate_sparing(&key_bytes(key), reads, TRIES, &mut budget());
        let removed = match invalidated {
            Ok(invalidated) => invalidated.removed.is_some(),
            Err(InvalidateError::History) => return self.declined(None),
            Err(InvalidateError::BudgetExhausted | InvalidateError::Contended) => {
                return Some(Outcome::Refused);
            }
            Err(_) => return Some(Outcome::Error),
        };
        let (revoked, kept) = (self.offered.drain(..)).partition(|(_, offer)| offer.key == key);
        self.offered = kept;
        (self.revoked).extend(revoked.into_iter().map(|(fill, _): (u64, Request)| fill));
        self.marks.feed += 1;
        match self.storage.advance_coverage(self.marks.feed) {
            Ok(_) if self.journal.is_some() => {
                let held = held.get().filter(|_| removed).unwrap_or(version);
                let versions = (version.min(held), version.max(held));
                self.covering.push(Covering {
                    id,
                    key: key_bytes(key),
                    versions,
                    removed,
                });
                None
            }
            Ok(_) => {
                self.settling.push(id);
                self.settling_records += u64::from(removed);
                None
            }
            Err(_) => Some(Outcome::Error),
        }
    }

    fn declined(&mut self, fill: Option<(u64, Request)>) -> Option<Outcome> {
        let Some(journal) = self.journal.as_deref_mut() else {
            return Some(Outcome::Refused);
        };
        let refused = journal.refused(self.storage);
        let ends = match refused {
            Refused::By(cause) => cause.ends(),
            Refused::Closed => return Some(Outcome::Error),
            Refused::Unread => None,
        };
        if let Some(word) = ends {
            self.ended.get_or_insert_with(|| word.to_owned());
            return None;
        }
        #[cfg(test)]
        if let Some(declines) = &mut self.declines {
            declines.push((fill.map(|(id, _)| id), refused));
        }
        match fill {
            Some(offer) if self.again => {
                self.offered.push(offer);
                None
            }
            _ => Some(Outcome::Refused),
        }
    }

    fn offer(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        for (id, request) in std::mem::take(&mut self.offered) {
            self.prepare(request);
            match self.start(id, request) {
                Some(Outcome::Refused) => self.offered.push((id, request)),
                Some(outcome) => ended.push((id, outcome)),
                None => {}
            }
        }
    }

    pub(crate) fn pending(&self) -> Option<u64> {
        self.offered.first().map(|(_, offer)| offer.key)
    }

    fn ready(
        &mut self,
        id: u64,
        request: Request,
        (pool, arrival): (&Pool, &Arrival),
        content: (Class, Body),
    ) -> Option<Outcome> {
        let Request {
            key,
            version,
            class,
            ..
        } = request;
        if self.lent.is_none() {
            return Some(Outcome::Error);
        }
        if self.staged.saturating_add(content.0.staged()) > self.staged_limit {
            self.unbegun = Some(Unbegun::Staged);
            return Some(Outcome::Refused);
        }
        let Some(slot) = arrival.offer(pool, id, (key, version, class)) else {
            return Some(Outcome::Error);
        };
        let begun = self.fill(id, request, (content.0, content.1, Some(slot)));
        let kept = self.claims.last().is_some_and(|claim| claim.id == id);
        if begun.is_some() && !kept {
            arrival.dropped(slot);
        }
        begun
    }

    fn receive(&mut self) {
        if let Some((_, arrival)) = self.pool.and_then(Pool::arriving) {
            arrival.receive();
        }
    }

    fn hand_over(&mut self) {
        if let (Some((_, arrival)), Some(lent)) =
            (self.pool.and_then(Pool::arriving), self.lent.as_mut())
        {
            arrival.hand_over(lent);
        }
    }

    fn publish_ended(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        let (mut at, mut looks, mut published) = (0, 0, false);
        while at < self.fills.len() {
            let fill = &self.fills[at].fill;
            let stage = match fill.progress(self.volume).failed {
                true => Stage::Failed,
                false if fill.is_ready(self.volume) => Stage::Ready,
                false => {
                    at += 1;
                    continue;
                }
            };
            if published && looks < LOOKS {
                looks += 1;
                self.receive();
                self.hand_over();
            }
            self.finish(at, stage, ended);
            published = true;
        }
    }

    fn progress(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        let Some((_, arrival)) = self.pool.and_then(Pool::arriving) else {
            return;
        };
        let mut at = 0;
        while at < self.fills.len() {
            let filling = &mut self.fills[at];
            let lent = match (filling.arrived, self.lent.as_ref()) {
                (Some(slot), Some(lent)) => {
                    arrival.lend(slot, lent, &mut filling.fill, self.volume)
                }
                _ => Lent::Failed,
            };
            match lent {
                Lent::Pending => {
                    super::holds::staged(filling.id, || filling.fill.progress(self.volume));
                    at += 1;
                }
                Lent::Failed => self.finish(at, Stage::Failed, ended),
                Lent::Wrong => self.finish(at, Stage::Wrong, ended),
            }
        }
    }

    fn finish(&mut self, at: usize, stage: Stage, ended: &mut Vec<(u64, Outcome)>) {
        let Filling {
            id,
            request,
            fill,
            body,
            arrived,
            ..
        } = self.fills.remove(at);
        let bytes = body.len();
        self.staged -= bytes;
        drop(body);
        self.departed = true;
        if let (Some((_, arrival)), Some(slot)) = (self.pool.and_then(Pool::arriving), arrived) {
            match stage {
                Stage::Ready => arrival.ended(slot),
                _ => arrival.dropped(slot),
            }
        }
        match stage {
            Stage::Ready => {}
            Stage::Wrong => return ended.push((id, Outcome::Mismatched)),
            Stage::Pending | Stage::Waiting | Stage::Failed => {
                return ended.push((id, Outcome::Error));
            }
        }
        super::holds::ready(id);
        match fill.publish(self.volume, u64::MAX, TRIES, &mut budget()) {
            Ok(lease) => {
                drop(lease);
                self.settling.push(id);
                self.settling_bytes = self.settling_bytes.saturating_add(bytes as u64);
                self.settling_records += 1;
                super::holds::published(id);
            }
            Err(FillPublishError::History(_)) => {
                if let Some(outcome) = self.declined(Some((id, request))) {
                    ended.push((id, outcome));
                }
            }
            Err(
                FillPublishError::IndexFull
                | FillPublishError::Contended
                | FillPublishError::BudgetExhausted,
            ) => ended.push((id, Outcome::Refused)),
            Err(_) => ended.push((id, Outcome::Error)),
        }
    }

    /// `advance` stages eligible fills in start order across `fills` and `waiting`. Entries in `waiting` are eligible only when `sends` is true. If staging returns `Stage::Waiting` and `spent()` is true, `advance` skips the rest of `waiting` for that call.
    fn advance(&mut self, sends: bool, ended: &mut Vec<(u64, Outcome)>) {
        let pool = self.pool;
        let (mut at, mut behind, mut shut) = (0, 0, !sends);
        loop {
            let waiting = self.waiting.get(behind).filter(|_| !shut);
            let waited = match (self.fills.get(at), waiting) {
                (None, None) => break,
                (Some(filling), Some(waiting)) => waiting.order < filling.order,
                (filling, _) => filling.is_none(),
            };
            let filling = match waited {
                true => &mut self.waiting[behind],
                false => &mut self.fills[at],
            };
            let ahead = filling.taken;
            let stage = filling.stage(self.volume, pool, sends);
            let took = filling.taken - ahead;
            self.taken = self.taken.saturating_add(took as u64);
            match (stage, waited) {
                (Stage::Pending, false) => at += 1,
                (Stage::Pending, true) => {
                    if let Some(filling) = self.waiting.remove(behind) {
                        self.fills.insert(at, filling);
                        at += 1;
                    }
                }
                (Stage::Waiting, true) => {
                    shut = self.spent();
                    behind += 1;
                }
                (Stage::Waiting, false) => {
                    let filling = self.fills.remove(at);
                    let older = |waiting: &Filling<'_, '_>| waiting.order < filling.order;
                    let to = self.waiting.partition_point(older);
                    self.waiting.insert(to, filling);
                    behind += usize::from(to <= behind);
                    shut |= self.spent();
                }
                (stage, true) => match self.waiting.remove(behind) {
                    Some(filling) => {
                        self.fills.insert(at, filling);
                        self.finish(at, stage, ended);
                    }
                    None => break,
                },
                (stage, false) => self.finish(at, stage, ended),
            }
        }
    }

    fn spent(&self) -> bool {
        self.volume.write_room() == 0 && super::binding::waiting_runs(self.volume) == 0
    }

    fn deliver(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        let (seed, keep, pool) = (self.seed, self.keep_hits, self.pool);
        let (timed, mut compared) = (self.timed, self.compared);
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
                    op,
                    info,
                    range,
                    chunk,
                } => {
                    let mut reading = self.reads.iter_mut().find(|reading| reading.op == op);
                    if let Some(reading) = reading.as_deref_mut() {
                        let version = info.identity().version;
                        let (key, len) = (reading.key, reading.class.staged());
                        let (first, check) = (reading.first).get_or_insert_with(|| {
                            let check = match pool {
                                None => Check::Drawn(Pattern::new(seed, key, version)),
                                Some(pool) => Check::Pooled(pool.slice(key, version, len)),
                            };
                            (info, check)
                        });
                        let bytes = chunk.bytes();
                        let start = reading.seen as u64;
                        let end = start.checked_add(bytes.len() as u64);
                        let placed = range.start == start
                            && Some(range.end) == end
                            && range.end <= info.payload_len();
                        let alike =
                            *first == info && info.identity().key == key_bytes(key) && placed;
                        let (matched, read) = match (check, pool) {
                            (Check::Drawn(pattern), _) => (pattern.matches(bytes), bytes.len()),
                            (Check::Pooled(Some(slice)), Some(pool)) => {
                                let (at, whole) = (reading.seen, reading.whole);
                                let began =
                                    (timed && slice.reads(at, bytes.len(), whole)).then(clock_ns);
                                let read = slice.compared(pool, at, bytes, whole);
                                if let Some(began) = began {
                                    let spent = began
                                        .zip(clock_ns())
                                        .and_then(|(began, ended)| ended.checked_sub(began));
                                    compared.ns = (compared.ns.zip(spent))
                                        .and_then(|(sum, spent)| sum.checked_add(spent));
                                }
                                read
                            }
                            (Check::Pooled(_), _) => (false, 0),
                        };
                        reading.labeled &= alike;
                        reading.matched &= matched;
                        compared.bytes = compared.bytes.saturating_add(read as u64);
                        reading.seen += bytes.len();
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
                    if let (Some(versions), Outcome::Hit, Some(info)) =
                        (self.versions.as_mut(), outcome, info)
                    {
                        versions.push((reading.id, info.identity().version));
                    }
                    if keep {
                        let read = info.filter(|info| {
                            status == ReadStatus::Complete
                                && info.identity().key == key_bytes(reading.key)
                                && reading.labeled
                                && !reading.relabeled(Some(*info))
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
        self.compared = compared;
    }
}

/// `judge` returns `Mismatched` regardless of `status` if a chunk fails comparison or labeling, `reading.seen` exceeds `reading.class.staged()`, or `reading.relabeled(info)` is true.
fn judge(reading: &Reading, info: Option<VerifiedReadInfo>, status: ReadStatus) -> Outcome {
    let Class { metadata, body } = reading.class;
    let length = reading.class.staged();
    let kept = reading.matched && reading.labeled && !reading.relabeled(info);
    if !kept || reading.seen > length {
        return Outcome::Mismatched;
    }
    let Some(info) = info.filter(|_| status == ReadStatus::Complete) else {
        return Outcome::Error;
    };
    let identity = info.identity();
    let version = (reading.asked).is_none_or(|asked| asked == identity.version);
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

pub(super) fn recorded(live: bool, open: bool, metadata: MetadataOutcome) -> Outcome {
    match (live && open, metadata) {
        (true, MetadataOutcome::Open) => Outcome::Acked,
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
        if request.op == Op::Fill
            && let Some(class) = class
            && self.staged.saturating_add(class.staged()) <= self.staged_limit
        {
            let (key, version, len) = (request.key, request.version, class.staged());
            prepared.body = match self.pool {
                None => try_content(self.seed, key, version, len).map(Body::Drawn),
                Some(pool) => pool.slice(key, version, len).map(Body::Pooled),
            };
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
        self.busy = true;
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
            (Op::Get, _) => self.get(id, request, class),
            (Op::Fill, None) => {
                self.unbegun = Some(Unbegun::Staged);
                Some(Outcome::Refused)
            }
            (Op::Fill, Some(body)) => match self.pool.and_then(Pool::arriving) {
                Some(arriving) => self.ready(id, request, arriving, (class, body)),
                None => self.fill(id, request, (class, body, None)),
            },
            (Op::Invalidate, _) => self.invalidate(id, request.key, request.version),
        }
    }

    fn begins(&mut self, id: u64, at_us: u64) -> u64 {
        let arrival = self.pool.and_then(Pool::arriving);
        arrival.map_or(at_us, |(_, arrival)| arrival.begins(id, at_us))
    }

    fn turn(&mut self, at_us: u64) {
        self.read_us = Some(at_us);
        super::seconds::turn(at_us);
        if let Some((_, arrival)) = self.pool.and_then(Pool::arriving) {
            arrival.turn(at_us);
        }
    }

    fn poll(&mut self) {
        self.rig.step(self.volume, &mut self.events);
        super::holds::polled(|id| {
            if self.rig.read_failure().is_some() || self.volume.is_lost() {
                return None;
            }
            let mut fills = self.fills.iter().chain(&self.waiting);
            let filling = fills.find(|filling| filling.id == id)?;
            Some(filling.fill.progress(self.volume))
        });
    }

    fn found(&self) -> bool {
        !self.events.is_empty()
    }

    fn work(&self) -> Work {
        let counted = self.volume.counters();
        Work {
            writes_submitted: counted.writes_submitted,
            writes_done: counted.writes_done,
            writes_failed: counted.writes_failed,
            metadata_submitted: counted.metadata_submitted,
            metadata_done: counted.metadata_done,
            metadata_failed: counted.metadata_failed,
            taken: self.taken,
        }
    }

    fn failed(&self) -> Option<String> {
        self.rig.read_failure()
    }

    fn ended(&self) -> Option<String> {
        self.ended.clone()
    }

    fn settle(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        let held = ended.len();
        ended.append(&mut self.early);
        if std::mem::replace(&mut self.owed, true) {
            self.tended(ended);
        }
        self.deliver(ended);
        ended.extend(self.revoked.drain(..).map(|id| (id, Outcome::Error)));
        match self.pool.and_then(Pool::arriving) {
            Some((_, arrival)) => {
                if let Some(lent) = self.lent.as_mut() {
                    arrival.verdicts(lent);
                }
                self.progress(ended);
                self.publish_ended(ended);
            }
            None => self.advance(false, ended),
        }
        self.acknowledge(ended);
        self.busy |= ended.len() > held;
    }

    fn tend(&mut self) {
        if std::mem::take(&mut self.owed) {
            let mut early = std::mem::take(&mut self.early);
            self.tended(&mut early);
            self.early = early;
        }
    }

    fn begins_more(&self, begun: usize) -> bool {
        begun == 0 || self.pool.and_then(Pool::arriving).is_none()
    }
}

impl<'a, R: Rig<'a>> Local<'_, '_, 'a, R> {
    fn tended(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        self.offer(ended);
        match self.pool.and_then(Pool::arriving).is_some() {
            true => {
                self.receive();
                self.progress(ended);
                self.hand_over();
            }
            false => self.advance(true, ended),
        }
        self.reclaim();
        let busy = std::mem::take(&mut self.busy);
        let due = match self.read_us.take() {
            Some(now_us) => {
                let waits = busy
                    && self.passed < crate::net::MAINTAIN_PASS_TURNS
                    && now_us.saturating_sub(self.logged_us) < crate::net::MAINTAIN_PASS_US;
                match waits {
                    true => self.passed += 1,
                    false => (self.passed, self.logged_us) = (0, now_us),
                }
                !waits
            }
            None => true,
        };
        if due {
            self.log(ended);
        }
    }

    fn log(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        if !self.planned {
            let _ = self.storage.certify(&mut budget());
            let _ = self.storage.service(&mut budget());
        }
        if let Some(journal) = self.journal.as_deref_mut() {
            let mut stepped = journal.certify(self.storage);
            journal.lends(self.volume);
            for waiting in std::mem::take(&mut self.covering) {
                match journal.covered(&waiting.key, waiting.versions) {
                    Ok(true) => {
                        self.settling.push(waiting.id);
                        self.settling_records += u64::from(waiting.removed);
                    }
                    Ok(false) => self.covering.push(waiting),
                    Err(cut) => {
                        ended.push((waiting.id, Outcome::Error));
                        stepped = stepped.and(Err(cut));
                    }
                }
            }
            stepped = stepped.and_then(|()| journal.beside(self.volume, true));
            if let Err(cut) = stepped {
                self.ended.get_or_insert(cut.what);
            }
        }
    }

    fn acknowledge(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        let journaled = match self.settling.is_empty() {
            true => Some(false),
            false => journaled(self.storage),
        };
        let Some(journaled) = journaled else {
            return;
        };
        let live = !self.volume.is_lost() && self.volume.readiness() == Readiness::Live;
        let metadata = self.volume.metadata_outcome();
        let outcome = match self.journal.as_deref_mut() {
            Some(journal) => {
                let outcome = recorded(live, journaled, metadata);
                if outcome == Outcome::Acked {
                    journal.acked(self.settling_records, self.settling_bytes);
                }
                Some(outcome)
            }
            None => settled(live && !journaled, self.volume.journal_settled(), metadata),
        };
        if let Some(outcome) = outcome {
            debug_assert!(self.settling.is_empty() || self.marks.retired());
            ended.extend(self.settling.drain(..).map(|id| (id, outcome)));
            (self.settling_bytes, self.settling_records) = (0, 0);
        }
    }
}
