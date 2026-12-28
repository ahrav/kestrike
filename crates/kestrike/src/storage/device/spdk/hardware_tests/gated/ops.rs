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
//! - BOUNDED: A fill or get still pending when its turn-clock wait expires has `BACKSTOP_US` more to finish.
//! - ENDING-KEPT: where a fill or an invalidation ends, the wire keeps what the end held ahead of its fold into
//!   the outcome (its word, a failed put's status, the fill's stage) for the turn whose `settle` hands the
//!   outcome out, or whose poll failed behind that end.
//! - LOAD-APART: a wire with a load ([`super::load`]) keeps that load's reads and refills beside the one
//!   operation of ONE-FLIGHT. The load begins on the first poll that finds as many acts taken and acknowledged
//!   as its pattern holds and none in flight. No act of the load counts among the acts the wire took or the
//!   owner acknowledged, none reaches `settle`, and none leaves an ending. A read of the load that completes
//!   with other bytes than its key's acknowledged fill holds fails the wire. While an operation of the channel
//!   is in flight or waits for its settle, the load opens no read and no refill.

use std::cell::RefCell;
use std::num::NonZeroU32;
use std::rc::Rc;
use std::sync::Arc;

use super::super::cell::ops::{Class, Op, Ops, Outcome, Request, Verified, content, key_bytes};
use super::endings::{Ended, Ending, Phase};
use super::load::{Plan, Tally, Targets};
use crate::failover::route::HighWater;
use crate::net::link::{LinkEnd, Net};
use crate::net::owner_tests::{OWNER, PRINCIPALS, configured_client, packet_arena};
use crate::net::ownership::Shard;
use crate::net::{
    Client, ClientConfig, FRAGMENT_LEN, FetchConfig, GetRefused, Invalidated, Outcome as Fetched,
    PacketPool, PrepareRefused, PutRefused, Releases, RequestId, SessionState, ShardRoutes, Status,
    SupplyRefused, UploadConfig, UploadOutcome,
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

/// Fragments of one get's window.
const WINDOW: u32 = 4;
/// Data boxes the client promises its channel's gets.
const BOXES: u32 = 16;
/// Control buffers the client's receive pool keeps from data use, which hold one batch of a poll.
const CONTROL: u32 = 8;

/// The retry budgets end a fill or get within [`WAIT_US`] when the owner stays silent. A client that carries
/// `load` asks a request slot for each of the load's reads and refills and promises each read its window beside
/// the channel's boxes.
fn config(load: Option<&Plan>) -> ClientConfig {
    let slots = load.map_or(OWNER.caps.slots, |load| {
        load.gets.saturating_add(load.puts).max(OWNER.caps.slots)
    });
    let reads = load.map_or(0, |load| load.gets);
    ClientConfig {
        endpoint: OWNER.endpoint,
        principal: PRINCIPALS[0],
        caps: crate::net::Caps {
            slots,
            ..OWNER.caps
        },
        fetch: FetchConfig {
            retry_us: 3_000,
            attempts: 30,
            window: WINDOW,
            boxes: BOXES.saturating_add(reads.saturating_mul(WINDOW)),
        },
        upload: UploadConfig {
            retry_us: 3_000,
            attempts: 20,
        },
        bootstrap_retry_us: 20_000,
        bootstrap_attempts: 50,
        batch: CONTROL,
    }
}

/// The datagrams a direction of the tenure's link queues: 64, and under `load` eight for each of its requests.
pub(super) fn link_capacity(load: Option<&Plan>) -> usize {
    let requests = load.map_or(0, |load| load.gets.saturating_add(load.puts));
    64.max(requests as usize * 8)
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
    /// Upload source slots of the client: [`SOURCES`], and a PUT window more for each refill of a load.
    sources: u32,
}

impl Memory {
    pub(super) fn new() -> Result<Self, String> {
        Self::holding(None)
    }

    /// The memory of a client that carries `load`: a release slot for each request, the receive boxes its
    /// configuration promises beside the control reserve, and a source slot for each fragment the refills'
    /// windows hold unconfirmed.
    pub(super) fn holding(load: Option<&Plan>) -> Result<Self, String> {
        let config = config(load);
        let mut budget = EngineBudget::new(match load {
            Some(_) => 1 << 24,
            None => 1 << 20,
        });
        let releases = Releases::new(config.caps.slots, &mut budget)
            .map_err(|error| format!("the client's release board {error:?}"))?;
        let refills = load.map_or(0, |load| load.puts);
        let sources = SOURCES.saturating_add(refills.saturating_mul(OWNER.put.window));
        let packets = match load {
            Some(_) => (CONTROL.saturating_add(config.fetch.boxes)).max(32),
            None => 32,
        };
        Ok(Self {
            packets: packet_arena(packets, 16_384),
            sourcing: crate::storage::owner_fixture::arena(sources),
            releases,
            sources,
        })
    }

    pub(super) fn pool(&self) -> Result<PacketPool<'_>, String> {
        PacketPool::new(&self.packets, PoolKind::PacketReceive, CONTROL)
            .map_err(|error| format!("the client's packet pool {error:?}"))
    }
}

/// The load a wire carries: its plan, its targets, its open reads and refills, and its tally.
struct Load {
    plan: Plan,
    targets: Targets,
    flights: Vec<Flight>,
    tally: Tally,
    begun: bool,
    /// Whether the load starts no further read and no further refill: its tenure's drain began.
    closed: bool,
}

type Wired<'m> = Client<'m, LinkEnd<'m>>;

struct Flight {
    id: u64,
    request: Request,
    end_us: u64,
    doing: Stage,
}

enum Stage {
    Fill(Filling),
    Invalidate(Invalidating),
    Get(Getting),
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
enum Retire {
    Upload(RequestId),
    Get(RequestId),
}

#[derive(Default)]
struct Step {
    outcome: Option<Outcome>,
    seen: Option<Seen>,
    retire: Option<Retire>,
    verified: Option<Verified>,
    refused_as: Option<Status>,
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
}

struct Filling {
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

    fn step(&mut self, client: &mut Wired<'_>, request: Request, at: Deadlines, past: u64) -> Step {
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
                refused_as: refused_as(outcome),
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
    fn supplied(&mut self, client: &mut Wired<'_>, id: RequestId) -> Result<(), SupplyRefused> {
        let fragment = FRAGMENT_LEN as usize;
        for _ in 0..=SOURCES {
            let from = (self.next as usize).saturating_mul(fragment);
            if from >= self.body.len() {
                return Ok(());
            }
            let to = from.saturating_add(fragment).min(self.body.len());
            match client.supply(id, self.next, &self.body[from..to]) {
                Ok(_) | Err(SupplyRefused::Index) => self.next = self.next.saturating_add(1),
                Err(SupplyRefused::Prefix(wanted)) if wanted != self.next => self.next = wanted,
                Err(refused) => return Err(refused),
            }
        }
        Ok(())
    }
}

struct Invalidating {
    key: [u8; 32],
    high: u64,
    sent: Vec<u64>,
    due_us: u64,
}

impl Invalidating {
    fn step(&mut self, client: &mut Wired<'_>, past: u64, at: Deadlines) -> Step {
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

struct Getting {
    lengths: (u32, u32),
    split: (u32, u32),
    manifests: (Option<(u32, u32)>, bool),
    get: Option<RequestId>,
    taken: Taken,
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
    fn step(&mut self, client: &mut Wired<'_>, request: Request, at: Deadlines, past: u64) -> Step {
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
            match self.manifests.0 {
                None => self.manifests.0 = Some(split),
                Some(seen) => self.manifests.1 |= seen != split,
            }
            self.taken.add(fragment.offset(), fragment.bytes());
        }
        let Some(fetched_as) = client.outcome(id) else {
            if at.late() {
                client.cancel(id);
                return Step::ended(Outcome::Error, Seen::Cancelled(Op::Get), retire);
            }
            return Step::default();
        };
        let taken = &mut self.taken;
        let outcome = fetched(fetched_as, taken.ordered);
        let seen = Seen::Fetched(
            fetched_as,
            usize::try_from(taken.consumed).unwrap_or(usize::MAX),
        );
        let split = self.manifests == (Some(self.split), false);
        let (outcome, verified) = judged(
            outcome,
            taken.over || !split,
            std::mem::take(&mut taken.bytes),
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

pub(super) fn refused_as(outcome: UploadOutcome) -> Option<Status> {
    match outcome {
        UploadOutcome::Failed(status) => Some(status),
        UploadOutcome::Published | UploadOutcome::NotStarted | UploadOutcome::Unknown => None,
    }
}

pub(super) fn fetched(outcome: Fetched, ordered: bool) -> Outcome {
    match outcome {
        Fetched::Complete if ordered => Outcome::Hit,
        Fetched::Missing => Outcome::Miss,
        _ => Outcome::Error,
    }
}

/// For a hit exceeding the largest class, `judged` returns `Outcome::Error` and supplies a version-0 `Verified`
/// with empty bytes.
pub(super) fn judged(outcome: Outcome, over: bool, bytes: Vec<u8>) -> (Outcome, Option<Verified>) {
    match (outcome, over) {
        (Outcome::Hit, false) => (Outcome::Hit, Some(Verified { version: 0, bytes })),
        (Outcome::Hit, true) => {
            let empty = Verified {
                version: 0,
                bytes: Vec::new(),
            };
            (Outcome::Error, Some(empty))
        }
        (outcome, _) => (outcome, None),
    }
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
    /// The largest metadata length and the largest body length among the shape's classes; every get uses them as
    /// its caps.
    caps: (u32, u32),
    /// `largest` limits accepted hits to the maximum combined metadata and body length of any class.
    largest: usize,
    plant: Plant,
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
    refused_as: Option<Status>,
    retiring: Vec<Retire>,
    /// The fills and invalidations the wire took, and those of them the owner acknowledged.
    taken: u64,
    acked: u64,
    load: Option<Load>,
}

/// The fills and invalidations of one tenure as its wire counts them: those it took, those the owner acknowledged,
/// and the one in flight. A get counts in none of them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Counts {
    pub(super) taken: u64,
    pub(super) acked: u64,
    pub(super) flight: Option<Request>,
}

impl<'m, 'c> Wire<'m, 'c> {
    pub(super) fn new(
        memory: (&'m Memory, &'m PacketPool<'m>),
        ends: (LinkEnd<'m>, Rc<RefCell<Net<'m>>>),
        shard: Shard,
        of: (u64, &'c [Class]),
    ) -> Result<Self, String> {
        Self::carrying(memory, ends, shard, of, None)
    }

    /// A wire that carries `load` over `memory`, which [`Memory::holding`] sized for that load.
    pub(super) fn carrying(
        (memory, pool): (&'m Memory, &'m PacketPool<'m>),
        (near, net): (LinkEnd<'m>, Rc<RefCell<Net<'m>>>),
        shard: Shard,
        (seed, classes): (u64, &'c [Class]),
        load: Option<Plan>,
    ) -> Result<Self, String> {
        let mut budget = EngineBudget::new(match load {
            Some(_) => 1 << 24,
            None => 1 << 20,
        });
        let capacity = NonZeroU32::new(ROUTES).ok_or("the route table's capacity")?;
        let routes = (ShardRoutes::new(capacity, &mut budget))
            .map_err(|error| format!("the client's routes {error:?}"))?;
        let routes = Arc::new(routes);
        let sources = crate::net::sources(&memory.sourcing, memory.sources, &mut budget)
            .map_err(|error| format!("the client's sources {error:?}"))?;
        let nonce = |bytes: &mut [u8; 16]| {
            *bytes = crate::net::boot_nonce()?;
            Ok(())
        };
        let client = crate::storage::contain(|| {
            let routes = Arc::clone(&routes);
            let releases = &memory.releases;
            let config = config(load.as_ref());
            configured_client(0, config, pool, releases, near, sources, nonce, routes)
        })
        .map_err(|_| "the client's initialization panicked".to_owned())?;
        let plant = PLANT.with(|plant| std::mem::take(&mut *plant.borrow_mut()));
        let caps = (classes.iter().copied().filter_map(lengths))
            .fold((0, 0), |(metadata, body), (m, b)| {
                (metadata.max(m), body.max(b))
            });
        let largest = (classes.iter())
            .map(|class| class.metadata.saturating_add(class.body))
            .max()
            .unwrap_or(0);
        Ok(Self {
            client,
            net,
            routes,
            shard,
            seed,
            classes,
            caps,
            largest,
            wait_us: plant.wait_us.unwrap_or(WAIT_US),
            plant,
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
            acked: 0,
            load: load.map(|plan| Load {
                plan,
                targets: Targets::default(),
                flights: Vec::new(),
                tally: Tally::default(),
                begun: false,
                closed: false,
            }),
        })
    }

    /// The tally of the wire's load once the load began, and `None` ahead of that and for a wire with no load.
    pub(super) fn loaded(&self) -> Option<Tally> {
        (self.load.as_ref())
            .filter(|load| load.begun)
            .map(|load| load.tally)
    }

    /// `close` ends the load's intake: it starts no further read and no further refill, and the ones open run
    /// to their ends, which [`Wire::in_flight`] counts until then.
    pub(super) fn close(&mut self) {
        if let Some(load) = self.load.as_mut() {
            load.closed = true;
        }
    }

    /// `counts` reads the counts with the act in flight. `start` counts an act as taken ahead of the first frame
    /// it sends, and `end` counts an acknowledgment on the turn whose `settle` hands it out.
    pub(super) fn counts(&self) -> Counts {
        let flight = self.flight.as_ref().map(|flight| flight.request);
        Counts {
            taken: self.taken,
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
        let loading = self.load.as_ref().map_or(0, |load| load.flights.len());
        usize::from(self.flight.is_some()) + usize::from(self.ended.is_some()) + cancelled + loading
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
        (self.refused_as.take()).map(|status| format!("{status:?}"))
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
            }
            let phase = match &flight.doing {
                Stage::Fill(filling) => filling.phase(),
                Stage::Invalidate(_) | Stage::Get(_) => None,
            };
            let request = flight.request;
            if let Some(load) = self.load.as_mut() {
                load.targets.settled(request, outcome);
            }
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
            let acked = match &self.flight {
                Some(Flight {
                    doing: Stage::Invalidate(asked),
                    ..
                }) => acknowledges(&asked.key, asked.high, &asked.sent, &invalidated),
                _ => false,
            };
            match acked {
                true => self.end(Outcome::Acked, Some(Ending::Acked)),
                false => self.note(Seen::Unmatched(invalidated)),
            }
        }
    }

    fn retired(&mut self) {
        let client = &mut self.client;
        self.retiring.retain(|retire| match *retire {
            Retire::Upload(id) => {
                client.abandon(id);
                !client.retire(id)
            }
            Retire::Get(id) => !client.retire(id),
        });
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
        let step = match &mut flight.doing {
            Stage::Fill(filling) => filling.step(client, flight.request, at, deadline_past),
            Stage::Invalidate(asked) => asked.step(client, past, at),
            Stage::Get(getting) => getting.step(client, flight.request, at, deadline_past),
        };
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

impl Wire<'_, '_> {
    /// One turn of the wire's load (LOAD-APART): it begins the load where the pattern stands acknowledged,
    /// steps each open read and refill, counts the ones that ended, and opens reads and refills up to the
    /// plan's counts.
    fn loading(&mut self) {
        let idle = self.flight.is_none() && self.ended.is_none();
        let Some(load) = self.load.as_mut() else {
            return;
        };
        if !load.begun {
            let acts = load.plan.acts;
            if !idle || (self.taken, self.acked) != (acts, acts) {
                return;
            }
            load.begun = true;
        }
        let (client, now_us) = (&mut self.client, self.now_us);
        let mut at = 0;
        while at < load.flights.len() {
            let flight = &mut load.flights[at];
            let deadlines = Deadlines {
                now_us,
                end_us: flight.end_us,
            };
            let step = match &mut flight.doing {
                Stage::Fill(filling) => filling.step(client, flight.request, deadlines, 0),
                Stage::Get(getting) => getting.step(client, flight.request, deadlines, 0),
                Stage::Invalidate(asked) => asked.step(client, 0, deadlines),
            };
            self.retiring.extend(step.retire);
            let Some(outcome) = step.outcome else {
                at += 1;
                continue;
            };
            let request = load.flights.swap_remove(at).request;
            match request.op {
                Op::Get => {
                    load.tally.reads += 1;
                    let class = self.classes.get(request.class);
                    let owed = class.map(|class| {
                        content(self.seed, request.key, request.version, class.staged())
                    });
                    let exact = step.verified.map(|read| Some(read.bytes) == owed);
                    match exact {
                        Some(true) => load.tally.hits += 1,
                        Some(false) => {
                            let (key, version) = (request.key, request.version);
                            self.failure.get_or_insert_with(|| {
                                format!(
                                    "a read of the load answered key {key} with other bytes than its \
                                     acknowledged fill at version {version} holds"
                                )
                            });
                        }
                        None => {}
                    }
                }
                Op::Fill => load.tally.acked += u64::from(outcome == Outcome::Acked),
                Op::Invalidate => {}
            }
        }
        // The channel's act comes first: while one is in flight the load opens nothing, so the requests it
        // holds open end and leave that act its slot.
        if load.closed || self.failure.is_some() || !idle {
            return;
        }
        let end_us = now_us.saturating_add(self.wait_us);
        let open = |load: &Load, op: Op| {
            let of = |flight: &&Flight| flight.request.op == op;
            load.flights.iter().filter(of).count()
        };
        while open(load, Op::Get) < load.plan.gets as usize {
            let Some(target) = load.targets.next_read() else {
                break;
            };
            let class = self.classes.get(target.class).copied();
            let Some(split) = class.and_then(lengths) else {
                break;
            };
            load.flights.push(Flight {
                id: 0,
                request: target.request(Op::Get),
                end_us,
                doing: Stage::Get(Getting {
                    lengths: self.caps,
                    split,
                    manifests: (None, false),
                    get: None,
                    taken: Taken::new(self.largest),
                }),
            });
        }
        while open(load, Op::Fill) < load.plan.puts as usize
            && load.tally.refills < load.plan.refills
        {
            let flights = &load.flights;
            let refilling = |key: u64| {
                let of =
                    |flight: &Flight| flight.request.op == Op::Fill && flight.request.key == key;
                flights.iter().any(of)
            };
            let Some(target) = load.targets.next_refill(refilling) else {
                break;
            };
            let class = self.classes.get(target.class).copied();
            let Some((class, lengths)) = class.and_then(|class| Some((class, lengths(class)?)))
            else {
                break;
            };
            load.tally.refills += 1;
            load.flights.push(Flight {
                id: 0,
                request: target.request(Op::Fill),
                end_us,
                doing: Stage::Fill(Filling {
                    lengths,
                    body: content(self.seed, target.key, target.version, class.staged()),
                    put: None,
                    prepared: false,
                    next: 0,
                }),
            });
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
        let class = self.classes.get(request.class).copied();
        let shaped = class.and_then(|class| Some((class, lengths(class)?)));
        let doing = match (request.op, class, shaped) {
            (Op::Invalidate, Some(_), _) => Stage::Invalidate(Invalidating {
                key: key_bytes(request.key),
                high: request.version,
                sent: Vec::new(),
                due_us: self.now_us,
            }),
            (Op::Fill, _, Some((class, lengths))) => Stage::Fill(Filling {
                lengths,
                body: content(self.seed, request.key, request.version, class.staged()),
                put: None,
                prepared: false,
                next: 0,
            }),
            (Op::Get, _, Some((_, split))) => Stage::Get(Getting {
                lengths: self.caps,
                split,
                manifests: (None, false),
                get: None,
                taken: Taken::new(self.largest),
            }),
            (Op::Invalidate, None, _) | (Op::Fill | Op::Get, _, None) => {
                self.last = Some(request);
                self.ended = Some((id, Outcome::Error));
                self.ending = (request.op != Op::Get).then_some(Ended {
                    request,
                    ending: Ending::Unstarted,
                    phase: None,
                });
                return None;
            }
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
        self.loading();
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
