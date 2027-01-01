//! The operations of a journal tenure: gets and fills over the tenure's open volume, made as the cell's operations make them, with a settle that holds for an open suffix log.
//!
//! - ACK-AT-PUBLICATION: with the log open, a fill reads `Acked` in the settle that published it, while the volume is live, its metadata is open and one try of the capture mutex reads the log open; a settle whose try does not take the mutex leaves the fill for the next settle. The publication appended the fill's record under the capture mutex ahead of its return. The record's block is queued for the volume's writer when it seals, and the acknowledgment does not wait for its write. A published fill whose settle reads a log that opened and is no longer open reads `Error`: a log that closed dropped the records of its open block.
//! - AS-THE-CELL: where the log never opened, a fill is acknowledged once its publication returned and the journal cell settled, which is the cell's rule for its fills, also under a capture pass that holds the log required for its own length. That the module's gets and fills then end with the cell's outcomes over the cell's device commands is claimed as far as a case over the simulated rig holds it: the sequences that case runs, each over a plan whose layout is the cell's. Equal layouts alone fix neither, since each storage draws the keys of its index's hash for itself.
//! - HIT-IS-THE-PATTERN: a get reads `Hit` only on a complete read under the requested key and at the requested version whose every byte is the pattern's of that key and version. The version is the request's: a read whose chunks or whose end state another version reads as a mismatch, also where its bytes are whole and follow the pattern of the version they state. The chunks are held to one response, as the ordinary arm of the cell's operations holds them: each states the information that the first stated, the key, the version and the split among them, and the range that follows the bytes ahead of it, inside that response's length, and the read's end states that information again.
//!
//! The module sends no invalidation: one ends `Error` at its start, ahead of every storage call. A fill's body is the pattern's bytes, allocated when the fill is prepared; an allocation that fails there aborts the process, where the cell's operations end that fill with `Error`.

use super::super::cell::ops::{
    Class, Drained, Op, Ops, Outcome, Pattern, Request, STAGED_LIMIT, TRIES, Verified, budget,
    content, key_bytes,
};
use super::tenure::{Journal, Logged, Tenure, journal_read, logged};
use super::tenure_form;
use crate::index::ShardIndex;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::warm_cycle::{Rig, RigVolume};
use crate::storage::{
    BeginError, CacheVersion, Decision, FillPublishError, FillReserveError, Grant, LookupError,
    MetadataOutcome, ReadEvent, ReadOp, ReadRefusal, ReadStatus, Readiness, ReceiveError,
    Registration, Storage, VerifiedReadInfo, WorkBudget, WritableFill,
};

struct Filling<'s, 'a> {
    id: u64,
    fill: WritableFill<'s, 'a, TestPlatform>,
    bytes: Vec<u8>,
    taken: usize,
}

enum Stage {
    Pending,
    Failed,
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
    /// The version that the get asked for: each chunk of the read and its end are held to it.
    asked: u64,
    op: ReadOp,
    class: Class,
    seen: usize,
    /// The pattern of the key at the version that was asked, which each chunk's bytes are compared with in their order.
    pattern: Pattern,
    matched: bool,
    /// The information that the read's first chunk stated: the response that each later chunk and the read's end are held to.
    first: Option<VerifiedReadInfo>,
    /// Each chunk so far stated the first chunk's information and the range that follows the bytes ahead of it, inside the response's length.
    labeled: bool,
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

/// [`Ops`] over an open tenure of the module: gets and fills. A fill is acknowledged as the module documentation states, and once the volume is lost, its readiness leaves `Live` or its metadata ends, each published fill reads `Error`. A fill the log refuses reads `Refused` and changes no membership. `start` passes a get to `Volume::read` and asks for up to `read_ahead` grants in the same call.
pub(crate) struct Journaled<'t, 's, 'a, R: Rig<'a>> {
    rig: &'t mut R,
    storage: &'s Storage<TestPlatform>,
    volume: &'t mut RigVolume<'s, 'a, R::Disk>,
    reader: Registration<'s, TestPlatform>,
    seed: u64,
    classes: &'t [Class],
    fills: Vec<Filling<'s, 'a>>,
    reads: Vec<Reading>,
    /// `draining` holds the id, the read and the judged outcome of each get whose `Done` arrived while `Volume::read_drained` returned false for its read. `deliver` moves a get from `draining` to `ended` when `Volume::read_drained` returns true for its read.
    draining: Vec<(u64, ReadOp, Outcome)>,
    drained: Drained,
    settling: Vec<u64>,
    events: Vec<ReadEvent<'a>>,
    departed: bool,
    staged: usize,
    prepared: Option<Prepared>,
    /// With `keep_hits`, each read retains its bytes for `verified` while the bytes seen stay within the requested class's record length; exceeding that length discards the entire retained buffer. With `keep_hits`, `get` panics if another get is reading or draining. [`keeping`](Self::keeping) sets it, between gets alone.
    keep_hits: bool,
    /// The most blocks that a settle read sealed and not yet written: each settle that ends published fills reads the log in its one take of the capture mutex.
    unwritten: u64,
    /// With `keep_hits`, a read's `Done` sets `verified` to `Some` for a complete read under the requested key, with an empty buffer where its metadata or body length differs from the requested class's, and to `None` for every other end. The caller takes `verified` after the `settle` that reports that get.
    pub(crate) verified: Option<Verified>,
}

impl<'t, 's, 'a, R: Rig<'a>> Journaled<'t, 's, 'a, R> {
    /// The operations of `tenure` over `rig`, with the pattern of `seed` and the size classes of the shape the tenure was planned for, in that shape's order, which the tenure keeps from its open; `None` where a class holds no byte, the storage admits no object of a class or registers no reader. The storage's caps are the largest metadata and the largest body of those classes, since the open built the storage from the same plan, and the rig's buffer arena is its caller's, sized for that shape. `rig` is the rig the tenure opened over, or an adapter over it, as the tenure's open states.
    pub(crate) fn new(
        rig: &'t mut R,
        tenure: &'t mut Tenure<'s, 'a, R::Disk>,
        seed: u64,
    ) -> Option<Self> {
        let (volume, classes) = tenure.parts();
        Self::over(rig, volume, seed, classes)
    }

    /// The operations over `volume`, the volume of an open tenure, with the pattern of `seed` and with `classes`, the size classes of the shape the tenure was planned for in that shape's order, as [`Journaled::new`] takes them from the tenure: for a caller that holds the tenure's set beside its volume, as a capture pass over the tenure does. `None` as [`Journaled::new`] states.
    pub(crate) fn over(
        rig: &'t mut R,
        volume: &'t mut RigVolume<'s, 'a, R::Disk>,
        seed: u64,
        classes: &'t [Class],
    ) -> Option<Self> {
        let storage = volume.storage();
        let fits = |class: &Class| {
            let decision = storage.decide_admission(Some(class.metadata), Some(class.body));
            class.staged() > 0 && !matches!(decision, Decision::Ineligible(_))
        };
        classes.iter().all(fits).then_some(())?;
        let reader = storage.register().ok()?;
        Some(Self {
            rig,
            storage,
            volume,
            reader,
            seed,
            classes,
            fills: Vec::new(),
            reads: Vec::new(),
            draining: Vec::new(),
            drained: Drained::default(),
            settling: Vec::new(),
            events: Vec::with_capacity(16),
            departed: true,
            staged: 0,
            prepared: None,
            keep_hits: false,
            unwritten: 0,
            verified: None,
        })
    }

    fn reclaim(&mut self) {
        if self.departed {
            let served = (self.storage).service_fills(ShardIndex(0), TRIES, &mut budget());
            self.departed = !served.is_ok_and(|report| !report.budget_exhausted);
        }
    }

    /// The gets this value reported from `draining`, by outcome.
    pub(crate) fn drained(&self) -> Drained {
        self.drained
    }

    /// The reading of the tenure's suffix log, as [`logged`] reads it: `None` where the log is not open, the storage is no longer live or one try of the capture mutex does not take it.
    pub(crate) fn logged(&self) -> Option<Logged> {
        logged(self.storage)
    }

    /// The most blocks of the log that a settle of this value read sealed and not yet written. A settle reads them only where it has published fills to end and its one try takes the capture mutex, in that same take, so the count holds what stood at those settles and not what stood between two of them.
    pub(crate) fn unwritten(&self) -> u64 {
        self.unwritten
    }

    /// Sets `keep_hits` to `hits` and returns whether the setting was taken. It is refused, with `keep_hits` as it stood, while a get is reading or draining: one setting holds for a get from its start to the `settle` that reports it, so a get keeps every byte its read delivers or none. The call itself never panics. With the retention on, one get runs at a time: a get of a class the tenure holds that starts while another get is reading or draining panics at its start, whatever its key, so a caller waits for a get's outcome, which is behind its read's `Done` where the read still drains, and takes `verified` ahead of the next get. With the retention off, gets run beside each other.
    #[must_use = "a refused change leaves the retention as it stood"]
    pub(crate) fn keeping(&mut self, hits: bool) -> bool {
        let idle = self.reads.is_empty() && self.draining.is_empty();
        if idle {
            self.keep_hits = hits;
        }
        idle
    }

    /// With `keep_hits`, `get` panics if another get is reading or draining: `verified` holds one get's bytes from its read's `Done` until the `settle` that reports it. The read is compared with the pattern of `request`'s key at `request`'s version, whatever version the object under that key states.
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
                    asked: version,
                    op,
                    class,
                    seen: 0,
                    pattern: Pattern::new(self.seed, key, version),
                    matched: true,
                    first: None,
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
        (class, bytes): (Class, Vec<u8>),
    ) -> Option<Outcome> {
        let Request { key, version, .. } = request;
        if self.staged.saturating_add(class.staged()) > STAGED_LIMIT {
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
                FillReserveError::BudgetExhausted
                | FillReserveError::Contended
                | FillReserveError::ObjectSlotsFull
                | FillReserveError::PayloadFull
                | FillReserveError::CleanReserve
                | FillReserveError::IndexFull
                | FillReserveError::RetiredPressure
                | FillReserveError::LeaseLimit,
            ) => Some(Outcome::Refused),
            // A storage-level fill is not asked whether the suffix log can take its record, so neither history
            // cause reaches this reservation; either one reads as an error, as every cause below does.
            Err(error) if tenure_form::reserve_unasked(&error) => Some(Outcome::Error),
            Err(_) => Some(Outcome::Error),
        }
    }

    /// Publishes each fill whose record is whole. A publication the log refuses, like one the index or a gate refuses, reads `Refused`. Removing a fill preserves the relative order of the remaining fills.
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
            if matches!(stage, Stage::Failed) {
                ended.push((id, Outcome::Error));
                continue;
            }
            match fill.publish(self.volume, u64::MAX, TRIES, &mut budget()) {
                Ok(lease) => {
                    drop(lease);
                    self.settling.push(id);
                }
                Err(error) if tenure_form::publish_refused(&error) => {
                    ended.push((id, Outcome::Refused))
                }
                Err(_) => ended.push((id, Outcome::Error)),
            }
        }
    }

    fn deliver(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        let keep = self.keep_hits;
        let mut events = std::mem::take(&mut self.events);
        let (volume, counted) = (&*self.volume, &mut self.drained);
        self.draining.retain(|&(id, op, outcome)| {
            let drained = volume.read_drained(op);
            if drained {
                ended.push((id, outcome));
                let count = match outcome {
                    Outcome::Hit => &mut counted.hit,
                    _ => &mut counted.other,
                };
                *count = count.saturating_add(1);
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
                        // A chunk of another key or of another version than the one asked is no byte of the object that was asked for, whatever pattern its bytes follow.
                        let identity = info.identity();
                        let asked = identity.version == reading.asked
                            && identity.key == key_bytes(reading.key);
                        // A chunk of another response than the first chunk's, or one that states another range than the bytes behind the ones seen, inside the response's length, is no next part of one object, whatever its bytes are.
                        let first = *reading.first.get_or_insert(info);
                        let start = reading.seen as u64;
                        let end = start.checked_add(chunk.bytes().len() as u64);
                        let placed = range.start == start
                            && Some(range.end) == end
                            && range.end <= info.payload_len();
                        reading.labeled &= first == info && placed;
                        reading.matched &= asked & reading.pattern.matches(chunk.bytes());
                        reading.seen += chunk.bytes().len();
                        if keep {
                            let length = reading.class.metadata + reading.class.body;
                            if reading.seen > length {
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

    /// The first half of a settle, in the order of the cell's: sends and publishes the fills, runs the storage's reclamation, certification and service, and then delivers the reads' events and grants their next chunks. A fill it published waits for [`Self::acknowledged`].
    pub(super) fn published(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        self.advance(ended);
        self.reclaim();
        let _ = self.storage.certify(&mut budget());
        let _ = self.storage.service(&mut budget());
        self.deliver(ended);
    }

    /// The second half of a settle: ends the published fills with the outcome that `settled` gives for the volume and for the log's state at one try of the capture mutex. It leaves them for the next settle where that try does not take the mutex or the storage is no longer live, and where `settled` holds them for the journal cell.
    pub(super) fn acknowledged(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        if self.settling.is_empty() {
            return;
        }
        let Some((journal, log)) = journal_read(self.storage) else {
            return;
        };
        if let Some(log) = log {
            self.unwritten = (self.unwritten).max(log.sealed.saturating_sub(log.written));
        }
        let live = !self.volume.is_lost() && self.volume.readiness() == Readiness::Live;
        let cell = self.volume.journal_settled();
        let outcome = settled(live, journal, cell, self.volume.metadata_outcome());
        if let Some(outcome) = outcome {
            ended.extend(self.settling.drain(..).map(|id| (id, outcome)));
        }
    }
}

fn judge(reading: &Reading, info: Option<VerifiedReadInfo>, status: ReadStatus) -> Outcome {
    let Class { metadata, body } = reading.class;
    let length = reading.class.staged();
    // Behind a first chunk the read's end states that chunk's information, as the cell's ordinary arm holds it.
    let relabeled = reading.first.is_some_and(|first| info != Some(first));
    let kept = reading.matched && reading.labeled && !relabeled;
    if !kept || reading.seen > length {
        return tenure_form::mismatched();
    }
    let Some(info) = info.filter(|_| status == ReadStatus::Complete) else {
        return Outcome::Error;
    };
    let identity = info.identity();
    let version = identity.version == reading.asked;
    let split = (info.metadata_len() as usize, info.body_len() as usize) == (metadata, body);
    let whole = split && reading.seen == length;
    if identity.key == key_bytes(reading.key) && version && whole {
        Outcome::Hit
    } else {
        tenure_form::mismatched()
    }
}

fn unread(refusal: ReadRefusal) -> Outcome {
    match refusal {
        ReadRefusal::PoolExhausted | ReadRefusal::OpsExhausted => Outcome::Refused,
        _ => Outcome::Error,
    }
}

/// The outcome of the published fills at one settle, or `None` while they wait: `live` is the volume unlost and at `Live`, `journal` the log's state at this settle's try, and `cell` the journal cell settled. The order is this: a volume that is lost or away from `Live`, and a log that opened and is no longer open, each end the fills with `Error`; where the log never opened the fills wait while the journal cell is busy, as the cell's do; and else the fills read `Acked` under open metadata and `Error` under any other.
fn settled(live: bool, journal: Journal, cell: bool, metadata: MetadataOutcome) -> Option<Outcome> {
    match (live, journal, metadata) {
        (false, ..) | (_, Journal::Closed, _) => Some(Outcome::Error),
        (true, Journal::Unopened, _) if !cell => None,
        (true, _, MetadataOutcome::Open) => Some(Outcome::Acked),
        (true, ..) => Some(Outcome::Error),
    }
}

impl<'a, R: Rig<'a>> Ops for Journaled<'_, '_, 'a, R> {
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
            && self.staged.saturating_add(class.staged()) <= STAGED_LIMIT
        {
            let bytes = content(self.seed, request.key, request.version, class.staged());
            prepared.body = Some(bytes);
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
        if !ready {
            return Some(Outcome::Error);
        }
        match (request.op, body) {
            (Op::Get, _) => self.get(id, request, class),
            (Op::Fill, None) => Some(Outcome::Refused),
            (Op::Fill, Some(bytes)) => self.fill(id, request, (class, bytes)),
            (Op::Invalidate, _) => Some(Outcome::Error),
        }
    }

    fn poll(&mut self) {
        self.rig.step(self.volume, &mut self.events);
    }

    fn failed(&self) -> Option<String> {
        self.rig.read_failure()
    }

    fn settle(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        self.published(ended);
        self.acknowledged(ended);
    }
}
