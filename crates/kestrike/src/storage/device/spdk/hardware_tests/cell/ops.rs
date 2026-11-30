//! The three operations of the owner seam (fill, invalidate, read) and their implementation over an open volume.

use std::path::Path;

use super::owner::{Marks, Tenure};
use crate::index::ShardIndex;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::seeded::SplitMix64;
use crate::storage::warm_cycle::{Rig, RigVolume};
use crate::storage::{
    BeginError, CacheVersion, Decision, FillPublishError, FillReserveError, InvalidateError,
    LookupError, ReadEvent, ReadOp, ReadRefusal, ReadStatus, ReceiveError, Registration, Storage,
    VerifiedReadInfo, WorkBudget, WritableFill,
};

pub(crate) const TRIES: usize = 2;
pub(crate) const SHARDS: usize = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Op {
    Get,
    Fill,
    Invalidate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    Hit,
    Miss,
    Acked,
    Refused,
    Error,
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
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Class {
    pub(crate) metadata: usize,
    pub(crate) body: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Request {
    pub(crate) op: Op,
    pub(crate) key: u64,
    pub(crate) version: u64,
    pub(crate) class: usize,
}

/// `start` begins an operation or returns its outcome at once. If `start` returns `None`, `step` on the same instance reports completion under the id passed to `start`.
pub(crate) trait Ops {
    fn start(&mut self, id: u64, request: Request) -> Option<Outcome>;

    fn step(&mut self, ended: &mut Vec<(u64, Outcome)>);
}

pub(crate) fn key_bytes(key: u64) -> [u8; 32] {
    let mut bytes = [0u8; 32];
    bytes[..8].copy_from_slice(b"cell-key");
    bytes[24..].copy_from_slice(&key.to_be_bytes());
    bytes
}

/// The pattern's bytes: a function of the seed, the key, the version and the length alone, drawn from SplitMix64.
pub(crate) fn content(seed: u64, key: u64, version: u64, len: usize) -> Vec<u8> {
    let first = SplitMix64::new(seed).next_u64();
    let second = SplitMix64::new(first ^ key).next_u64();
    let mut stream = SplitMix64::new(SplitMix64::new(second ^ version).next_u64());
    let mut bytes = Vec::with_capacity(len.next_multiple_of(8));
    while bytes.len() < len {
        bytes.extend_from_slice(&stream.next_u64().to_le_bytes());
    }
    bytes.truncate(len);
    bytes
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

struct Reading {
    id: u64,
    key: u64,
    op: ReadOp,
    len: usize,
    bytes: Vec<u8>,
    info: Option<VerifiedReadInfo>,
}

/// [`Ops`] over an open volume. A tenure that opened warm removes the owner file, synced, before its first fill or invalidation starts; a fill or an invalidation is acknowledged once its call returned and the journal settled. A get is a hit only on `Done { Complete }` with the pattern's bytes under the verified key.
pub(crate) struct Local<'t, 's, 'a, R: Rig<'a>> {
    rig: &'t mut R,
    dir: &'t Path,
    storage: &'s Storage<TestPlatform>,
    volume: &'t mut RigVolume<'s, 'a, R::Disk>,
    marks: &'t mut Marks,
    reader: Registration<'s, TestPlatform>,
    seed: u64,
    classes: &'t [Class],
    fills: Vec<Filling<'s, 'a>>,
    reads: Vec<Reading>,
    settling: Vec<u64>,
    events: Vec<ReadEvent<'a>>,
    departed: bool,
    pub(crate) verified: Option<Verified>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Verified {
    pub(crate) version: u64,
    pub(crate) bytes: Vec<u8>,
}

impl<'t, 's, 'a, R: Rig<'a>> Local<'t, 's, 'a, R> {
    pub(crate) fn new(
        rig: &'t mut R,
        dir: &'t Path,
        tenure: &'t mut Tenure<'s, 'a, R::Disk>,
        seed: u64,
        classes: &'t [Class],
    ) -> Option<Self> {
        let storage = tenure.storage;
        let fits = |class: &Class| {
            let decision = storage.decide_admission(Some(class.metadata), Some(class.body));
            !matches!(decision, Decision::Ineligible(_))
        };
        classes.iter().all(fits).then_some(())?;
        Some(Self {
            rig,
            dir,
            storage: tenure.storage,
            volume: &mut tenure.volume,
            marks: &mut tenure.marks,
            reader: tenure.storage.register().ok()?,
            seed,
            classes,
            fills: Vec::new(),
            reads: Vec::new(),
            settling: Vec::new(),
            events: Vec::with_capacity(16),
            departed: true,
            verified: None,
        })
    }

    fn reclaim(&mut self) {
        if self.departed {
            let served = (self.storage).service_fills(ShardIndex(0), TRIES, &mut budget());
            self.departed = !served.is_ok_and(|report| !report.budget_exhausted);
        }
    }

    pub(crate) fn in_flight(&self) -> usize {
        self.fills.len() + self.reads.len() + self.settling.len()
    }

    fn retire(&mut self) -> bool {
        if !self.marks.retired {
            self.marks.retired = super::state::retire(self.dir, super::state::OWNER).is_ok();
        }
        self.marks.retired
    }

    fn get(&mut self, id: u64, key: u64, class: Class) -> Option<Outcome> {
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
                let len = class.metadata + class.body;
                self.reads.push(Reading {
                    id,
                    key,
                    op,
                    len,
                    bytes: Vec::with_capacity(len),
                    info: None,
                });
                None
            }
            Err(refused) => Some(match refused.refusal {
                ReadRefusal::PoolExhausted | ReadRefusal::OpsExhausted | ReadRefusal::Submit(_) => {
                    Outcome::Refused
                }
                _ => Outcome::Error,
            }),
        }
    }

    fn fill(&mut self, id: u64, key: u64, version: u64, class: Class) -> Option<Outcome> {
        self.reclaim();
        let attempt = match (self.storage).begin_fill(
            &key_bytes(key),
            CacheVersion(version),
            TRIES,
            &mut budget(),
        ) {
            Ok(attempt) => attempt,
            Err(
                BeginError::BudgetExhausted
                | BeginError::Contended
                | BeginError::InProgress
                | BeginError::FillSlotsFull,
            ) => return Some(Outcome::Refused),
            Err(_) => return Some(Outcome::Error),
        };
        let (metadata, body) = (Some(class.metadata), Some(class.body));
        let Decision::Admit(admitted) = self.storage.decide_admission(metadata, body) else {
            self.departed = true;
            return Some(Outcome::Refused);
        };
        let reserved = attempt.reserve_storage(admitted, metadata, body, TRIES, &mut budget());
        self.departed |= reserved.is_err();
        match reserved {
            Ok(fill) => {
                self.fills.push(Filling {
                    id,
                    fill,
                    bytes: content(self.seed, key, version, class.metadata + class.body),
                    taken: 0,
                });
                None
            }
            Err(
                FillReserveError::BudgetExhausted
                | FillReserveError::Contended
                | FillReserveError::ObjectSlotsFull
                | FillReserveError::PayloadFull
                | FillReserveError::CleanReserve
                | FillReserveError::IndexFull
                | FillReserveError::RetiredPressure
                | FillReserveError::LeaseLimit,
            ) => Some(Outcome::Refused),
            Err(_) => Some(Outcome::Error),
        }
    }

    fn invalidate(&mut self, id: u64, key: u64) -> Option<Outcome> {
        match self
            .storage
            .invalidate(&key_bytes(key), TRIES, &mut budget())
        {
            Ok(_) => {}
            Err(
                InvalidateError::BudgetExhausted
                | InvalidateError::Contended
                | InvalidateError::History,
            ) => {
                return Some(Outcome::Refused);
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

    fn advance(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        let mut at = 0;
        while at < self.fills.len() {
            let filling = &mut self.fills[at];
            let progress = filling.fill.progress(self.volume);
            if progress.failed {
                self.departed = true;
                ended.push((self.fills.swap_remove(at).id, Outcome::Error));
                continue;
            }
            if !progress.is_ready() {
                if progress.submitted_units < progress.len_units {
                    let mut io = WorkBudget::with_io(0, usize::MAX, usize::MAX);
                    match filling.fill.receive(
                        self.volume,
                        &filling.bytes[filling.taken..],
                        &mut io,
                    ) {
                        Ok(count) => filling.taken += count,
                        Err(
                            ReceiveError::PoolExhausted
                            | ReceiveError::TableFull
                            | ReceiveError::Bootstrapping
                            | ReceiveError::Budget(_),
                        ) => {}
                        Err(_) => {
                            self.departed = true;
                            ended.push((self.fills.swap_remove(at).id, Outcome::Error));
                            continue;
                        }
                    }
                }
                at += 1;
                continue;
            }
            let Filling { id, fill, .. } = self.fills.swap_remove(at);
            self.departed = true;
            match fill.publish(self.volume, u64::MAX, TRIES, &mut budget()) {
                Ok(lease) => {
                    drop(lease);
                    self.settling.push(id);
                }
                Err(
                    FillPublishError::IndexFull
                    | FillPublishError::Contended
                    | FillPublishError::BudgetExhausted
                    | FillPublishError::History,
                ) => ended.push((id, Outcome::Refused)),
                Err(_) => ended.push((id, Outcome::Error)),
            }
        }
    }

    fn deliver(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        let mut events = std::mem::take(&mut self.events);
        for event in events.drain(..) {
            match event {
                ReadEvent::Chunk {
                    op, info, chunk, ..
                } => {
                    if let Some(reading) = self.reads.iter_mut().find(|reading| reading.op == op) {
                        reading.bytes.extend_from_slice(chunk.bytes());
                        reading.info = Some(info);
                    }
                    let _ = self.volume.grant_read(op);
                }
                ReadEvent::Done { op, info, status } => {
                    let Some(at) = self.reads.iter().position(|reading| reading.op == op) else {
                        continue;
                    };
                    let reading = self.reads.swap_remove(at);
                    let info = info.or(reading.info);
                    let outcome = self.judge(&reading, info, status);
                    self.verified = info
                        .filter(|info| {
                            status == ReadStatus::Complete
                                && info.identity().key == key_bytes(reading.key)
                        })
                        .map(|info| Verified {
                            version: info.identity().version,
                            bytes: reading.bytes,
                        });
                    ended.push((reading.id, outcome));
                }
            }
        }
        self.events = events;
    }

    fn judge(
        &self,
        reading: &Reading,
        info: Option<VerifiedReadInfo>,
        status: ReadStatus,
    ) -> Outcome {
        let Some(info) = info.filter(|_| status == ReadStatus::Complete) else {
            return Outcome::Error;
        };
        let identity = info.identity();
        let expected = content(self.seed, reading.key, identity.version, reading.len);
        if identity.key == key_bytes(reading.key) && reading.bytes == expected {
            Outcome::Hit
        } else {
            Outcome::Error
        }
    }
}

impl<'a, R: Rig<'a>> Ops for Local<'_, '_, 'a, R> {
    fn start(&mut self, id: u64, request: Request) -> Option<Outcome> {
        let Some(&class) = self.classes.get(request.class) else {
            return Some(Outcome::Error);
        };
        if request.op != Op::Get && !self.retire() {
            return Some(Outcome::Error);
        }
        match request.op {
            Op::Get => self.get(id, request.key, class),
            Op::Fill => self.fill(id, request.key, request.version, class),
            Op::Invalidate => self.invalidate(id, request.key),
        }
    }

    fn step(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        self.rig.step(self.volume, &mut self.events);
        self.deliver(ended);
        self.advance(ended);
        self.reclaim();
        let _ = self.storage.certify(&mut budget());
        let _ = self.storage.service(&mut budget());
        if self.volume.journal_settled() && !self.settling.is_empty() {
            let outcome = if self.retire() {
                Outcome::Acked
            } else {
                Outcome::Error
            };
            ended.extend(self.settling.drain(..).map(|id| (id, outcome)));
        }
    }
}
