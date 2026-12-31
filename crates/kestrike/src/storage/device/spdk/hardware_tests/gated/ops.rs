//! The cell's [`Ops`] use the cache's wire client to reach the gated owner's endpoint over the memory link. The
//! client sends each fill, invalidation and get as frames.
//!
//! Invariants:
//!
//! - ONE-FLIGHT: at most one operation is in flight, and its end reaches `settle` under the id `start` took.
//! - ACK-BY-OWNER: a fill reads `Acked` only on `UploadOutcome::Published`, and an invalidation only on an
//!   `Invalidated` that names its key, its interval and a request number this operation sent.
//! - HIT-ON-COMPLETE: a get reads `Hit` only where the client's get ended `Complete` with its fragments taken in
//!   order. `Getting::step` builds a `Verified` from the taken bytes only for a `Hit`.
//! - CLASS-FIRST: a request whose class names no class of the shape ends `Error` before any frame is sent.
//! - JUDGED-BEHIND-LATE: in a tenure that was given `late`, and in no other, a get that the owner ended with
//!   the status `IntegrityError` ends in the judged-error form, `Error` beside a version-0 `Verified` with no
//!   bytes. The owner ends a get so at its first read of a damaged object. Once the volume's own second read
//!   has confirmed the damage the object is evicted, and a later get of its key is a miss in every tenure.
//!   A first extent whose header names another key is no such end: the owner answers it as a miss in
//!   every tenure.
//!   In every tenure a complete get past the shape's caps or of another split than its class takes that form
//!   too, and each other end of a get that is no hit and no miss is an `Error` with no `Verified`.
//! - BOUNDED: A fill or get still pending when its turn-clock wait expires has `BACKSTOP_US` more to finish.
//! - ENDING-KEPT: where a fill or an invalidation ends, the wire keeps what the end held ahead of its fold into
//!   the outcome (its word, a failed put's status, the fill's stage) for the turn whose `settle` hands the
//!   outcome out, or whose poll failed behind that end.

use std::cell::{Cell, RefCell};
use std::num::NonZeroU32;
use std::rc::Rc;
use std::sync::Arc;

use super::super::cell::ops::{Class, Op, Ops, Outcome, Request, Verified, content, key_bytes};
use super::endings::{Ended, Ending, Phase};
use crate::failover::route::HighWater;
use crate::net::link::{LinkEnd, Net};
use crate::net::owner_tests::{MEASURED_OWNER, OWNER, PRINCIPALS, configured_client, packet_arena};
use crate::net::ownership::Shard;
use crate::net::{
    Client, ClientConfig, Datagrams, FRAGMENT_LEN, FetchConfig, FragmentGeometry, GetRefused,
    Invalidated, Outcome as Fetched, PacketPool, PrepareRefused, PutRefused, Releases, RequestId,
    SessionState, ShardRoutes, Status, SupplyRefused, UploadConfig, UploadOutcome,
};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{BufferArena, CacheVersion, EngineBudget, PoolKind};

/// Upload source slots; each holds one fragment the owner has not yet confirmed.
const SOURCES: u32 = 8;
/// Each operation's wait, in microseconds of the turn clock.
const WAIT_US: u64 = 5_000_000;
/// Microseconds of the turn clock between two sends of one invalidation.
pub(super) const RESEND_US: u64 = 20_000;
/// A fill or get still pending `BACKSTOP_US` after its wait expires triggers cancellation.
pub(super) const BACKSTOP_US: u64 = 100_000;
/// The TTL is approximately 49.7 days.
const TTL_MS: u32 = u32::MAX;
const ROUTES: u32 = 8;

/// The retry budgets end a fill or get within [`WAIT_US`] when the owner stays silent.
fn config() -> ClientConfig {
    ClientConfig {
        endpoint: OWNER.endpoint,
        principal: PRINCIPALS[0],
        caps: MEASURED_OWNER.caps,
        fetch: FetchConfig {
            retry_us: 3_000,
            attempts: 30,
            window: 4,
            boxes: 16,
        },
        upload: UploadConfig {
            retry_us: 3_000,
            attempts: 20,
        },
        bootstrap_retry_us: 20_000,
        bootstrap_attempts: 50,
        batch: 8,
    }
}

/// A planted fault for one tenure's operations. [`Wire::new`] takes the thread's plant and leaves the default.
#[derive(Default)]
pub(super) struct Plant {
    pub(super) wait_us: Option<u64>,
    /// `high_past` increases each outgoing INVALIDATE's upper bound; the operation still waits for confirmation of
    /// its original interval.
    pub(super) high_past: u64,
    pub(super) deadline_past_us: u64,
    /// The link callback receives the in-flight request or the completed request and its outcome each turn, as
    /// available.
    pub(super) link: Option<Link>,
    pub(super) seen: Option<Rc<RefCell<Vec<Seen>>>>,
    /// Once raised, the wire's next poll fails, as a poll does whose transport failed. Every poll of the wire
    /// reads it, so the plant costs the path of a hit and of a fill one load and one branch on each poll.
    pub(super) broken: Rc<Cell<bool>>,
}

pub(super) type Link = Box<dyn for<'x> FnMut((Option<Request>, Option<Outcome>), &mut Net<'x>)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Seen {
    Uploaded(UploadOutcome),
    /// A get's end with the count of bytes taken.
    Fetched(Fetched, usize),
    /// The wait expired during an invalidation or while a fill or get awaited client admission.
    Late(Op),
    Cancelled(Op),
    Unmatched(Invalidated),
    Refused(Op),
}

impl Seen {
    /// The endings record's word for what the end of a fill or of an invalidation shows, and `None` for what
    /// only a get or no end shows.
    fn ending(self) -> Option<Ending> {
        match self {
            Self::Uploaded(outcome) => Some(Ending::uploaded(outcome)),
            Self::Late(_) => Some(Ending::Late),
            Self::Cancelled(_) => Some(Ending::Cancelled),
            Self::Refused(_) => Some(Ending::Unsent),
            Self::Fetched(..) | Self::Unmatched(_) => None,
        }
    }
}

thread_local! {
    pub(super) static PLANT: RefCell<Plant> = RefCell::new(Plant::default());
}

pub(super) struct Memory {
    packets: BufferArena<TestPlatform>,
    sourcing: BufferArena<TestPlatform>,
    releases: Releases,
}

impl Memory {
    pub(super) fn new() -> Result<Self, String> {
        let mut budget = EngineBudget::new(1 << 20);
        let releases = Releases::new(config().caps.slots, &mut budget)
            .map_err(|error| format!("the client's release board {error:?}"))?;
        Ok(Self {
            packets: packet_arena(32, 16_384),
            sourcing: crate::storage::owner_fixture::arena(SOURCES),
            releases,
        })
    }

    pub(super) fn pool(&self) -> Result<PacketPool<'_>, String> {
        PacketPool::new(&self.packets, PoolKind::PacketReceive, 8)
            .map_err(|error| format!("the client's packet pool {error:?}"))
    }
}

type Wired<'m> = Client<'m, LinkEnd<'m>>;

struct Flight {
    id: u64,
    request: Request,
    end_us: u64,
    doing: Stage,
}

pub(super) enum Stage {
    Fill(Filling),
    Invalidate(Invalidating),
    Get(Getting),
}

pub(super) type Limits = ((u32, u32), usize);

pub(super) fn limits(classes: &[Class]) -> Limits {
    let caps = (classes.iter().copied().filter_map(lengths))
        .fold((0, 0), |(metadata, body), (m, b)| {
            (metadata.max(m), body.max(b))
        });
    let largest = (classes.iter().map(Class::staged)).max().unwrap_or(0);
    (caps, largest)
}

impl Stage {
    /// The stage of `request` over `classes`. `late` states whether the tenure was given `late`: a get's stage
    /// judges its end by it ([`ended`]).
    pub(super) fn of(
        request: Request,
        (classes, (caps, largest)): (&[Class], Limits),
        seed: u64,
        now_us: u64,
        late: bool,
    ) -> Option<Self> {
        let class = classes.get(request.class).copied();
        let shaped = class.and_then(|class| Some((class, lengths(class)?)));
        match (request.op, class, shaped) {
            (Op::Invalidate, Some(_), _) => Some(Self::Invalidate(Invalidating {
                key: key_bytes(request.key),
                high: request.version,
                sent: Vec::new(),
                due_us: now_us,
            })),
            (Op::Fill, _, Some((class, lengths))) => Some(Self::Fill(Filling {
                lengths,
                body: content(seed, request.key, request.version, class.staged()),
                put: None,
                prepared: false,
                next: 0,
            })),
            (Op::Get, _, Some((_, split))) => Some(Self::Get(Getting {
                lengths: caps,
                split,
                manifests: (None, false),
                get: None,
                taken: Taken::new(largest),
                late,
            })),
            (Op::Invalidate, None, _) | (Op::Fill | Op::Get, _, None) => None,
        }
    }

    pub(super) fn step<'m, D: Datagrams<'m>>(
        &mut self,
        client: &mut Client<'m, D>,
        request: Request,
        at: Deadlines,
        (high_past, deadline_past): (u64, u64),
    ) -> Step {
        match self {
            Self::Fill(filling) => filling.step(client, request, at, deadline_past),
            Self::Invalidate(asked) => asked.step(client, high_past, at),
            Self::Get(getting) => getting.step(client, request, at, deadline_past),
        }
    }

    /// Whether the client took this operation: a fill's PUT, a GET, or a frame of an INVALIDATE.
    pub(super) fn offered(&self) -> bool {
        match self {
            Self::Invalidate(asked) => !asked.sent.is_empty(),
            Self::Fill(filling) => filling.put.is_some(),
            Self::Get(getting) => getting.get.is_some(),
        }
    }

    pub(super) fn taken(&self) -> Option<(bool, &[u8])> {
        match self {
            Self::Get(getting) => Some((getting.taken.ordered, &getting.taken.bytes)),
            Self::Fill(_) | Self::Invalidate(_) => None,
        }
    }

    pub(super) fn acknowledged(&self, invalidated: &Invalidated) -> bool {
        match self {
            Self::Invalidate(asked) => {
                acknowledges(&asked.key, asked.high, &asked.sent, invalidated)
            }
            Self::Fill(_) | Self::Get(_) => false,
        }
    }

    /// Whether the transport took a frame of an invalidation: `sent` holds a request number, which the client
    /// returns only where the transport took the INVALIDATE. A fill reads `false` to its end: the client sends
    /// an upload's frames on its own poll and the wire reads no answer of the transport for them, so a fill has
    /// no such point, and [`Wire::end`] counts it as carried with its acknowledgment. A get counts in none of
    /// the wire's counts.
    fn sent(&self) -> bool {
        matches!(self, Self::Invalidate(asked) if !asked.sent.is_empty())
    }
}

/// `Deadlines` compares the turn clock's reading `now_us` with an operation's wait. The wait passes at `end_us`,
/// and the operation is late `BACKSTOP_US` after `end_us`.
#[derive(Clone, Copy)]
pub(super) struct Deadlines {
    pub(super) now_us: u64,
    pub(super) end_us: u64,
}

impl Deadlines {
    pub(super) fn passed(self) -> bool {
        self.now_us >= self.end_us
    }

    pub(super) fn left(self) -> u64 {
        self.end_us.saturating_sub(self.now_us)
    }

    pub(super) fn late(self) -> bool {
        self.now_us >= self.end_us.saturating_add(BACKSTOP_US)
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) enum Retire {
    Upload(RequestId),
    Get(RequestId),
}

impl Retire {
    pub(super) fn retired<'m, D: Datagrams<'m>>(self, client: &mut Client<'m, D>) -> bool {
        match self {
            Self::Upload(id) => {
                client.abandon(id);
                client.retire(id)
            }
            Self::Get(id) => client.retire(id),
        }
    }
}

#[derive(Default)]
pub(super) struct Step {
    pub(super) outcome: Option<Outcome>,
    seen: Option<Seen>,
    pub(super) retire: Option<Retire>,
    pub(super) verified: Option<Verified>,
    pub(super) refused_as: Option<String>,
}

impl Step {
    fn ended(outcome: Outcome, seen: Seen, retire: Option<Retire>) -> Self {
        Self {
            outcome: Some(outcome),
            seen: Some(seen),
            retire,
            verified: None,
            refused_as: None,
        }
    }

    fn error(retire: Option<Retire>) -> Self {
        Self {
            outcome: Some(Outcome::Error),
            retire,
            ..Self::default()
        }
    }

    pub(super) fn unsent(&self) -> bool {
        matches!(self.seen, Some(Seen::Uploaded(UploadOutcome::NotStarted)))
    }
}

pub(super) struct Filling {
    lengths: (u32, u32),
    body: Vec<u8>,
    put: Option<RequestId>,
    prepared: bool,
    next: u32,
}

impl Filling {
    /// The fill's stage as the endings record words it.
    fn phase(&self) -> Option<Phase> {
        Phase::of(self.put.is_some(), self.prepared, self.next)
    }

    fn step<'m, D: Datagrams<'m>>(
        &mut self,
        client: &mut Client<'m, D>,
        request: Request,
        at: Deadlines,
        past: u64,
    ) -> Step {
        let Some(id) = self.put else {
            if at.passed() {
                return Step::ended(Outcome::Error, Seen::Late(Op::Fill), None);
            }
            let (key, version) = (key_bytes(request.key), CacheVersion(request.version));
            match client.put(key, version, at.now_us, at.left().saturating_add(past)) {
                Ok(id) => self.put = Some(id),
                Err(PutRefused::RequestPressure) => {}
                // A put's call never returns the spent request numbers; they stand with the refusals that end the fill.
                Err(
                    PutRefused::NoSession
                    | PutRefused::Unrouted
                    | PutRefused::Interval
                    | PutRefused::RequestNumbersSpent,
                ) => {
                    return Step::ended(Outcome::Error, Seen::Refused(Op::Fill), None);
                }
            }
            return Step::default();
        };
        let retire = Some(Retire::Upload(id));
        if let Some(outcome) = client.put_outcome(id) {
            return Step {
                refused_as: refused_as(outcome, self.phase()),
                ..Step::ended(uploaded(outcome), Seen::Uploaded(outcome), retire)
            };
        }
        if at.late() {
            client.cancel(id);
            return Step::ended(Outcome::Error, Seen::Cancelled(Op::Fill), retire);
        }
        if !self.prepared {
            let (metadata, body) = self.lengths;
            match client.prepare(id, metadata, body, TTL_MS) {
                Ok(()) => self.prepared = true,
                Err(PrepareRefused::Phase) => return Step::default(),
                Err(PrepareRefused::Mismatch | PrepareRefused::Ttl) => {
                    client.cancel(id);
                    return Step::error(retire);
                }
            }
        }
        match self.supplied(client, id) {
            Ok(()) => Step::default(),
            Err(SupplyRefused::Length) => {
                client.cancel(id);
                Step::error(retire)
            }
            Err(_) => Step::default(),
        }
    }

    /// Each call allows `SOURCES + 1` supply attempts, including attempts that redirect `next` to a requested
    /// prefix.
    fn supplied<'m, D: Datagrams<'m>>(
        &mut self,
        client: &mut Client<'m, D>,
        id: RequestId,
    ) -> Result<(), SupplyRefused> {
        // The engine gives the first fragment's length once the owner's READY arrived, and takes no fragment before.
        let Some(first) = client.put_first(id) else {
            return Err(SupplyRefused::NotReady);
        };
        let total = self.body.len() as u64;
        for _ in 0..=SOURCES {
            if u64::from(self.next) >= FragmentGeometry::cut_fragments(first, total) {
                return Ok(());
            }
            let range = FragmentGeometry::cut_fragment(first, self.next, total);
            let (from, to) = (range.start as usize, range.end as usize);
            match client.supply(id, self.next, &self.body[from..to]) {
                Ok(_) | Err(SupplyRefused::Index) => self.next = self.next.saturating_add(1),
                Err(SupplyRefused::Prefix(wanted)) if wanted != self.next => self.next = wanted,
                Err(refused) => return Err(refused),
            }
        }
        Ok(())
    }
}

pub(super) struct Invalidating {
    key: [u8; 32],
    high: u64,
    sent: Vec<u64>,
    due_us: u64,
}

impl Invalidating {
    fn step<'m, D: Datagrams<'m>>(
        &mut self,
        client: &mut Client<'m, D>,
        past: u64,
        at: Deadlines,
    ) -> Step {
        if at.passed() {
            return Step::ended(Outcome::Error, Seen::Late(Op::Invalidate), None);
        }
        if at.now_us < self.due_us {
            return Step::default();
        }
        self.due_us = at.now_us.saturating_add(RESEND_US);
        match client.invalidate(self.key, 1, self.high.saturating_add(past)) {
            Ok(request) => self.sent.push(request),
            Err(PutRefused::RequestPressure) => {}
            // A client whose request numbers are spent sends no later INVALIDATE, so the step ends refused in place of a resend.
            Err(
                PutRefused::NoSession
                | PutRefused::Unrouted
                | PutRefused::Interval
                | PutRefused::RequestNumbersSpent,
            ) => {
                return Step::ended(Outcome::Error, Seen::Refused(Op::Invalidate), None);
            }
        }
        Step::default()
    }
}

pub(super) struct Getting {
    lengths: (u32, u32),
    split: (u32, u32),
    manifests: (Option<(u32, u32)>, bool),
    get: Option<RequestId>,
    taken: Taken,
    /// Whether the tenure was given `late`, as the wire read it.
    late: bool,
}

/// `Taken` accumulates the fragments of one get. `add` discards a fragment whose offset differs from `consumed`
/// and clears `ordered`. `add` sets `over` when a fragment would carry `bytes` past `largest`.
pub(super) struct Taken {
    pub(super) largest: usize,
    pub(super) bytes: Vec<u8>,
    pub(super) consumed: u64,
    pub(super) ordered: bool,
    pub(super) over: bool,
}

impl Taken {
    pub(super) fn new(largest: usize) -> Self {
        Self {
            largest,
            bytes: Vec::new(),
            consumed: 0,
            ordered: true,
            over: false,
        }
    }

    pub(super) fn add(&mut self, offset: u64, fragment: &[u8]) {
        if offset != self.consumed {
            self.ordered = false;
            return;
        }
        self.consumed = self.consumed.saturating_add(fragment.len() as u64);
        self.over |= self.bytes.len().saturating_add(fragment.len()) > self.largest;
        if !self.over {
            self.bytes.extend_from_slice(fragment);
        }
    }
}

impl Getting {
    fn step<'m, D: Datagrams<'m>>(
        &mut self,
        client: &mut Client<'m, D>,
        request: Request,
        at: Deadlines,
        past: u64,
    ) -> Step {
        let Some(id) = self.get else {
            if at.passed() {
                return Step::ended(Outcome::Error, Seen::Late(Op::Get), None);
            }
            let ((metadata, body), key) = (self.lengths, key_bytes(request.key));
            let wait = at.left().saturating_add(past);
            match client.get(key, metadata, body, at.now_us, wait) {
                Ok(id) => self.get = Some(id),
                Err(GetRefused::ReceivePressure | GetRefused::RequestPressure) => {}
                Err(GetRefused::NoSession | GetRefused::Unrouted) => {
                    return Step::ended(Outcome::Error, Seen::Refused(Op::Get), None);
                }
            }
            return Step::default();
        };
        let retire = Some(Retire::Get(id));
        while let Some(fragment) = client.take(id) {
            let manifest = fragment.manifest();
            let split = (manifest.metadata_len, manifest.body_len);
            self.took(split, fragment.offset(), fragment.bytes());
        }
        let Some(fetched_as) = client.outcome(id) else {
            if at.late() {
                client.cancel(id);
                return Step::ended(Outcome::Error, Seen::Cancelled(Op::Get), retire);
            }
            return Step::default();
        };
        self.ended(fetched_as, retire)
    }

    pub(super) fn took(&mut self, split: (u32, u32), offset: u64, bytes: &[u8]) {
        match self.manifests.0 {
            None => self.manifests.0 = Some(split),
            Some(seen) => self.manifests.1 |= seen != split,
        }
        self.taken.add(offset, bytes);
    }

    pub(super) fn ended(&mut self, fetched_as: Fetched, retire: Option<Retire>) -> Step {
        let taken = &mut self.taken;
        let outcome = fetched(fetched_as, taken.ordered);
        let seen = Seen::Fetched(
            fetched_as,
            usize::try_from(taken.consumed).unwrap_or(usize::MAX),
        );
        let split = self.manifests == (Some(self.split), false);
        let bytes = match outcome {
            Outcome::Hit => std::mem::take(&mut taken.bytes),
            _ => Vec::new(),
        };
        let (outcome, verified) = ended(
            (fetched_as, self.late),
            (taken.ordered, taken.over || !split),
            bytes,
        );
        Step {
            verified,
            ..Step::ended(outcome, seen, retire)
        }
    }
}

fn lengths(class: Class) -> Option<(u32, u32)> {
    Some((
        u32::try_from(class.metadata).ok()?,
        u32::try_from(class.body).ok()?,
    ))
}

pub(super) fn uploaded(outcome: UploadOutcome) -> Outcome {
    match outcome {
        UploadOutcome::Published => Outcome::Acked,
        UploadOutcome::Failed(_) => Outcome::Refused,
        UploadOutcome::NotStarted | UploadOutcome::Unknown => Outcome::Error,
    }
}

/// The word the owner's reply states beside a fill it refused: the failed put's status, at every stage the put
/// had reached, so the caller of a fill reads the cause of each refusal. A put that ended at its BEGIN, with no
/// PREPARE taken by the client, states the status alone, as `Covered`: the owner reads a version's coverage
/// at the BEGIN, and the check of a covered fill passes that bare word alone. A put that failed behind its
/// BEGIN, at the owner's reservation or later, states the status with a mark, as `Contended behind the BEGIN`:
/// a reservation is refused `Contended` for other causes than coverage, a suffix log that cannot record the
/// fill among them. A failed put with no stage states none, since the client admitted no such put, and so does
/// every other end.
pub(super) fn refused_as(outcome: UploadOutcome, phase: Option<Phase>) -> Option<String> {
    match (outcome, phase) {
        (UploadOutcome::Failed(status), Some(Phase::Begin)) => Some(format!("{status:?}")),
        (UploadOutcome::Failed(status), Some(Phase::Reserve | Phase::Data)) => {
            Some(format!("{status:?} behind the BEGIN"))
        }
        (UploadOutcome::Failed(_), None) => None,
        (UploadOutcome::Published | UploadOutcome::NotStarted | UploadOutcome::Unknown, _) => None,
    }
}

pub(super) fn fetched(outcome: Fetched, ordered: bool) -> Outcome {
    match outcome {
        Fetched::Complete if ordered => Outcome::Hit,
        Fetched::Missing => Outcome::Miss,
        _ => Outcome::Error,
    }
}

/// The judged-error form of a get: `Outcome::Error` beside a version-0 `Verified` with empty bytes. The cell's
/// commands read it as a hit whose bytes are those of no version.
fn judged_error() -> (Outcome, Option<Verified>) {
    let empty = Verified {
        version: 0,
        bytes: Vec::new(),
    };
    (Outcome::Error, Some(empty))
}

/// For a hit exceeding the largest class, `judged` returns the judged-error form: `Outcome::Error` and a
/// version-0 `Verified` with empty bytes.
pub(super) fn judged(outcome: Outcome, over: bool, bytes: Vec<u8>) -> (Outcome, Option<Verified>) {
    match (outcome, over) {
        (Outcome::Hit, false) => (Outcome::Hit, Some(Verified { version: 0, bytes })),
        (Outcome::Hit, true) => judged_error(),
        (outcome, _) => (outcome, None),
    }
}

/// `refuted` reads whether a get ended because the owner refused the object at its integrity check: the
/// owner's status `IntegrityError` for a header or a chunk that its verification refused and for a layout or a
/// manifest that is not the object's, with bytes handed out ahead of the refusal or with none. A first extent
/// whose header names another key is no such end: the owner answers it as a miss.
pub(super) fn refuted(outcome: Fetched) -> bool {
    let refused = Status::IntegrityError;
    outcome == Fetched::Failed(refused) || outcome == Fetched::Incomplete(refused)
}

/// `ended` judges the end `fetched_as` of a get whose fragments came `ordered` and `over` the caps or not, in a
/// tenure that was given `late` or not.
///
/// Behind `late` a read the owner [`refuted`] takes the judged-error form and hands out none of `bytes`: a late
/// write that changed bytes behind a recovery ends a read so at its first read, and the form has the cycle's
/// commands read a hit with other bytes where a bare error would read as a tolerated timeout. A later get of
/// that key is a miss, which the cycle's commands judge as every miss. In every other tenure, and for every
/// other end, the get ends as [`fetched`] and [`judged`] read it.
pub(super) fn ended(
    (fetched_as, late): (Fetched, bool),
    (ordered, over): (bool, bool),
    bytes: Vec<u8>,
) -> (Outcome, Option<Verified>) {
    if late && refuted(fetched_as) {
        return judged_error();
    }
    judged(fetched(fetched_as, ordered), over, bytes)
}

pub(super) fn acknowledges(
    key: &[u8; 32],
    high: u64,
    sent: &[u64],
    invalidated: &Invalidated,
) -> bool {
    invalidated.key == *key
        && (invalidated.low, invalidated.high) == (1, high)
        && sent.contains(&invalidated.request)
}

pub(super) struct Wire<'m, 'c> {
    client: Wired<'m>,
    net: Rc<RefCell<Net<'m>>>,
    routes: Arc<ShardRoutes>,
    shard: Shard,
    seed: u64,
    classes: &'c [Class],
    limits: Limits,
    plant: Plant,
    /// Whether the tenure that runs on the wire's thread was given `late`, read from the thread's watch when the
    /// wire is built. The watch is installed ahead of the tenure and stays for its length.
    late: bool,
    wait_us: u64,
    turn: u64,
    now_us: u64,
    opened: bool,
    failure: Option<String>,
    flight: Option<Flight>,
    last: Option<Request>,
    ended: Option<(u64, Outcome)>,
    /// What the last fill or invalidation to end held at its end, until [`Wire::take_ending`] takes it. A
    /// tenure with no endings record never takes it, and the next end replaces it.
    ending: Option<Ended>,
    verified: Option<Verified>,
    refused_as: Option<String>,
    retiring: Vec<Retire>,
    /// The fills and invalidations the wire took, those of them it counts as carried, and those of them the
    /// owner acknowledged. An invalidation is carried from the step on which the transport took its first
    /// frame, as [`Stage::sent`] reads it, and a fill from its acknowledgment.
    taken: u64,
    carried: u64,
    acked: u64,
}

/// The fills and invalidations of one tenure as its wire counts them: those it took, those it counts as
/// carried, those the owner acknowledged, and the one in flight. A get counts in none of them. An act is taken
/// at its start, ahead of its first frame, so `taken` counts an act that sent nothing. `carried` counts an
/// invalidation from the turn the transport took its first frame, and a fill from its acknowledgment: the wire
/// reads no answer of the transport for a fill's frame, so a fill has no earlier point. Every acknowledged act
/// is a carried one, and `carried` less `acked` is the count of the invalidations of which the transport took a
/// frame and which hold no acknowledgment.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Counts {
    pub(super) taken: u64,
    pub(super) carried: u64,
    pub(super) acked: u64,
    pub(super) flight: Option<Request>,
}

impl<'m, 'c> Wire<'m, 'c> {
    pub(super) fn new(
        (memory, pool): (&'m Memory, &'m PacketPool<'m>),
        (near, net): (LinkEnd<'m>, Rc<RefCell<Net<'m>>>),
        shard: Shard,
        (seed, classes): (u64, &'c [Class]),
    ) -> Result<Self, String> {
        let mut budget = EngineBudget::new(1 << 20);
        let capacity = NonZeroU32::new(ROUTES).ok_or("the route table's capacity")?;
        let routes = (ShardRoutes::new(capacity, &mut budget))
            .map_err(|error| format!("the client's routes {error:?}"))?;
        let routes = Arc::new(routes);
        let sources = crate::net::sources(&memory.sourcing, SOURCES, &mut budget)
            .map_err(|error| format!("the client's sources {error:?}"))?;
        let nonce = |bytes: &mut [u8; 16]| {
            *bytes = crate::net::boot_nonce()?;
            Ok(())
        };
        let client = crate::storage::contain(|| {
            let routes = Arc::clone(&routes);
            let releases = &memory.releases;
            configured_client(0, config(), pool, releases, near, sources, nonce, routes)
        })
        .map_err(|_| "the client's initialization panicked".to_owned())?;
        let plant = PLANT.with(|plant| std::mem::take(&mut *plant.borrow_mut()));
        Ok(Self {
            client,
            net,
            routes,
            shard,
            seed,
            classes,
            limits: limits(classes),
            wait_us: plant.wait_us.unwrap_or(WAIT_US),
            plant,
            late: super::instants::given_late(),
            turn: 0,
            now_us: 0,
            opened: false,
            failure: None,
            flight: None,
            last: None,
            ended: None,
            ending: None,
            verified: None,
            refused_as: None,
            retiring: Vec::new(),
            taken: 0,
            carried: 0,
            acked: 0,
        })
    }

    /// `counts` reads the counts with the act in flight. `start` counts an act as taken ahead of the first frame
    /// it sends, `progress` counts an invalidation as carried on the step at which the transport takes its
    /// first frame, and `end` counts an acknowledgment, and with it a fill as carried, on the turn whose
    /// `settle` hands it out.
    pub(super) fn counts(&self) -> Counts {
        let flight = self.flight.as_ref().map(|flight| flight.request);
        Counts {
            taken: self.taken,
            carried: self.carried,
            acked: self.acked,
            flight: flight.filter(|request| request.op != Op::Get),
        }
    }

    pub(super) fn at(&mut self, now_us: u64) {
        self.now_us = self.now_us.max(now_us);
    }

    pub(super) fn ready(&self) -> bool {
        let bound = matches!(self.routes.route(self.shard), Some(HighWater::Bound(_)));
        self.client.state() == SessionState::Active && bound
    }

    /// `in_flight` counts active operations, ended operations awaiting settlement, and cancelled uploads awaiting a
    /// client outcome.
    pub(super) fn in_flight(&self) -> usize {
        let undecided = |retire: &&Retire| match retire {
            Retire::Upload(id) => self.client.put_outcome(*id).is_none(),
            Retire::Get(_) => false,
        };
        let cancelled = self.retiring.iter().filter(undecided).count();
        usize::from(self.flight.is_some()) + usize::from(self.ended.is_some()) + cancelled
    }

    pub(super) fn take_verified(&mut self) -> Option<Verified> {
        self.verified.take()
    }

    /// What the last fill or invalidation to end held at its end, ahead of its fold into the outcome. An armed
    /// serving turn takes it in the turn that settles that end, or that returns the wire's failure ahead of
    /// the settle, so it finds none of an earlier end; a get leaves nothing to take.
    pub(super) fn take_ending(&mut self) -> Option<Ended> {
        self.ending.take()
    }

    pub(super) fn take_refused_as(&mut self) -> Option<String> {
        self.refused_as.take()
    }

    fn note(&self, seen: Seen) {
        if let Some(log) = &self.plant.seen {
            log.borrow_mut().push(seen);
        }
    }

    fn end(&mut self, outcome: Outcome, ending: Option<Ending>) {
        if let Some(flight) = self.flight.take() {
            if outcome == Outcome::Acked {
                self.acked += 1;
                self.carried += u64::from(matches!(flight.doing, Stage::Fill(_)));
            }
            let phase = match &flight.doing {
                Stage::Fill(filling) => filling.phase(),
                Stage::Invalidate(_) | Stage::Get(_) => None,
            };
            let request = flight.request;
            self.ending = ending
                .filter(|_| request.op != Op::Get)
                .map(|ending| Ended {
                    request,
                    ending,
                    phase,
                });
            self.last = Some(request);
            self.ended = Some((flight.id, outcome));
        }
    }

    fn acknowledged(&mut self) {
        while let Some(invalidated) = self.client.take_invalidated() {
            let acked = (self.flight.as_ref())
                .is_some_and(|flight| flight.doing.acknowledged(&invalidated));
            match acked {
                true => self.end(Outcome::Acked, Some(Ending::Acked)),
                false => self.note(Seen::Unmatched(invalidated)),
            }
        }
    }

    fn retired(&mut self) {
        let client = &mut self.client;
        self.retiring.retain(|retire| !retire.retired(client));
    }

    /// A flight expires when the turn clock reaches its bound: the backstop for an admitted fill or get, the wait
    /// for an invalidation and for a fill or get awaiting client admission.
    fn expired(&self) -> bool {
        self.flight.as_ref().is_some_and(|flight| {
            let at = Deadlines {
                now_us: self.now_us,
                end_us: flight.end_us,
            };
            match &flight.doing {
                Stage::Fill(Filling { put: Some(_), .. })
                | Stage::Get(Getting { get: Some(_), .. }) => at.late(),
                Stage::Fill(_) | Stage::Get(_) | Stage::Invalidate(_) => at.passed(),
            }
        })
    }

    fn progress(&mut self) {
        let (client, past) = (&mut self.client, self.plant.high_past);
        let deadline_past = self.plant.deadline_past_us;
        let Some(flight) = self.flight.as_mut() else {
            return;
        };
        let at = Deadlines {
            now_us: self.now_us,
            end_us: flight.end_us,
        };
        let unsent = !flight.doing.sent();
        let past = (past, deadline_past);
        let step = (flight.doing).step(client, flight.request, at, past);
        if unsent && flight.doing.sent() {
            self.carried += 1;
        }
        self.retiring.extend(step.retire);
        if let Some(seen) = step.seen {
            self.note(seen);
        }
        if let Some(outcome) = step.outcome {
            self.verified = step.verified;
            // A step that ends with nothing seen is a fill whose prepare or supply the client refused.
            let ending = step.seen.map_or(Some(Ending::Shape), Seen::ending);
            self.refused_as = step.refused_as;
            self.end(outcome, ending);
        }
    }
}

impl Ops for Wire<'_, '_> {
    fn start(&mut self, id: u64, request: Request) -> Option<Outcome> {
        if self.flight.is_some() || self.ended.is_some() {
            return Some(Outcome::Error);
        }
        self.verified = None;
        self.refused_as = None;
        let end_us = self.now_us.saturating_add(self.wait_us);
        let shape = (self.classes, self.limits);
        let Some(doing) = Stage::of(request, shape, self.seed, self.now_us, self.late) else {
            self.last = Some(request);
            self.ended = Some((id, Outcome::Error));
            self.ending = (request.op != Op::Get).then_some(Ended {
                request,
                ending: Ending::Unstarted,
                phase: None,
            });
            return None;
        };
        if request.op != Op::Get {
            self.taken += 1;
        }
        self.flight = Some(Flight {
            id,
            request,
            end_us,
            doing,
        });
        None
    }

    fn poll(&mut self) {
        if self.plant.broken.get() {
            (self.failure).get_or_insert_with(|| "the link was broken".to_owned());
        }
        if self.failure.is_some() {
            return;
        }
        if !self.opened {
            self.client.session(self.now_us);
            self.opened = true;
        }
        self.turn = self.turn.saturating_add(1);
        self.net.borrow_mut().advance(self.turn);
        // An expired flight ends before the client's poll receives this turn's replies.
        if self.expired() {
            self.progress();
        }
        let report = self.client.poll(self.now_us);
        if let Some(error) = report.failed {
            self.failure = Some(format!("the link failed with {error:?}"));
        }
        if self.client.state() == SessionState::Failed {
            (self.failure).get_or_insert_with(|| "the client's session failed".to_owned());
        }
        self.acknowledged();
        self.retired();
        self.progress();
        let turned = match (&self.flight, self.ended) {
            (Some(flight), _) => (Some(flight.request), None),
            (None, Some((_, outcome))) => (self.last, Some(outcome)),
            (None, None) => (None, None),
        };
        if let Some(link) = self.plant.link.as_mut() {
            link(turned, &mut self.net.borrow_mut());
        }
    }

    fn failed(&self) -> Option<String> {
        self.failure.clone()
    }

    fn settle(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        ended.extend(self.ended.take());
    }
}
