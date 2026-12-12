//! The cell's [`Ops`] use the cache's wire client to reach the gated owner's endpoint over the memory link. The
//! client sends each fill, invalidation and get as frames.
//!
//! Invariants:
//!
//! - ONE-FLIGHT: at most one operation is in flight, and its end reaches `settle` under the id `start` took.
//! - ACK-BY-OWNER: a fill reads `Acked` only on `UploadOutcome::Published`, and an invalidation only on an
//!   `Invalidated` that names its key, its interval and a request number this operation sent.
//! - HIT-ON-COMPLETE: a get reads `Hit` only where the client's get ended `Complete` with its fragments taken in
//!   order, and only such a get hands its bytes on as `Verified`.
//! - BOUNDED: each operation ends by its wait on the turn clock.

use std::cell::RefCell;
use std::num::NonZeroU32;
use std::rc::Rc;
use std::sync::Arc;

use super::super::cell::ops::{Class, Op, Ops, Outcome, Request, Verified, content, key_bytes};
use crate::failover::route::HighWater;
use crate::net::link::{LinkEnd, Net};
use crate::net::owner_tests::{OWNER, PRINCIPALS, configured_client, packet_arena};
use crate::net::ownership::Shard;
use crate::net::{
    Client, ClientConfig, FRAGMENT_LEN, FetchConfig, Invalidated, Outcome as Fetched, PacketPool,
    PrepareRefused, PutRefused, Releases, RequestId, SessionState, ShardRoutes, SupplyRefused,
    UploadConfig, UploadOutcome,
};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{BufferArena, CacheVersion, EngineBudget, PoolKind};

/// Upload source slots; each holds one fragment the owner has not yet confirmed.
const SOURCES: u32 = 8;
/// Each operation's wait, in microseconds of the turn clock.
pub(super) const WAIT_US: u64 = 5_000_000;
/// Microseconds of the turn clock between two sends of one invalidation.
pub(super) const RESEND_US: u64 = 20_000;
const TTL_MS: u32 = 60_000;
const ROUTES: u32 = 8;

/// The retry budgets end a fill or get within [`WAIT_US`] when the owner stays silent.
pub(super) fn config() -> ClientConfig {
    ClientConfig {
        endpoint: OWNER.endpoint,
        principal: PRINCIPALS[0],
        caps: OWNER.caps,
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
    /// The link callback receives the in-flight request or the completed request and its outcome each turn, as
    /// available.
    pub(super) link: Option<Link>,
}

pub(super) type Link = Box<dyn for<'x> FnMut((Option<Request>, Option<Outcome>), &mut Net<'x>)>;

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

struct Flight {
    id: u64,
    request: Request,
    end_us: u64,
    stage: Stage,
}

enum Stage {
    Fill {
        class: Class,
        body: Vec<u8>,
        put: Option<RequestId>,
        prepared: bool,
        next: u32,
    },
    Invalidate {
        key: [u8; 32],
        high: u64,
        sent: Vec<u64>,
        due_us: u64,
    },
    Get {
        class: Class,
        get: Option<RequestId>,
        bytes: Vec<u8>,
        ordered: bool,
    },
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
    client: Client<'m, LinkEnd<'m>>,
    net: Rc<RefCell<Net<'m>>>,
    routes: Arc<ShardRoutes>,
    shard: Shard,
    seed: u64,
    classes: &'c [Class],
    plant: Plant,
    turn: u64,
    now_us: u64,
    opened: bool,
    failure: Option<String>,
    flight: Option<Flight>,
    last: Option<Request>,
    ended: Option<(u64, Outcome)>,
    verified: Option<Verified>,
    retiring: Vec<(RequestId, bool)>,
    pub(super) unmatched: u64,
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
            configured_client(
                0,
                config(),
                pool,
                &memory.releases,
                near,
                sources,
                nonce,
                routes,
            )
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
            plant,
            turn: 0,
            now_us: 0,
            opened: false,
            failure: None,
            flight: None,
            last: None,
            ended: None,
            verified: None,
            retiring: Vec::new(),
            unmatched: 0,
        })
    }

    pub(super) fn at(&mut self, now_us: u64) {
        self.now_us = self.now_us.max(now_us);
    }

    pub(super) fn ready(&self) -> bool {
        let bound = matches!(self.routes.route(self.shard), Some(HighWater::Bound(_)));
        self.client.state() == SessionState::Active && bound
    }

    pub(super) fn in_flight(&self) -> usize {
        usize::from(self.flight.is_some()) + usize::from(self.ended.is_some())
    }

    pub(super) fn take_verified(&mut self) -> Option<Verified> {
        self.verified.take()
    }

    fn end(&mut self, outcome: Outcome) {
        if let Some(flight) = self.flight.take() {
            self.last = Some(flight.request);
            self.ended = Some((flight.id, outcome));
        }
    }

    fn acknowledged(&mut self) {
        while let Some(invalidated) = self.client.take_invalidated() {
            let acked = match &self.flight {
                Some(Flight {
                    stage:
                        Stage::Invalidate {
                            key, high, sent, ..
                        },
                    ..
                }) => acknowledges(key, *high, sent, &invalidated),
                _ => false,
            };
            match acked {
                true => self.end(Outcome::Acked),
                false => self.unmatched = self.unmatched.saturating_add(1),
            }
        }
    }

    fn retired(&mut self) {
        let client = &mut self.client;
        self.retiring.retain(|&(id, unknown)| {
            if unknown {
                client.abandon(id);
            }
            !client.retire(id)
        });
    }

    fn progress(&mut self) {
        let (now, wait) = (self.now_us, self.plant.wait_us.unwrap_or(WAIT_US));
        let Self {
            client,
            flight,
            verified,
            retiring,
            plant,
            ..
        } = self;
        let Some(Flight {
            request,
            end_us,
            stage,
            ..
        }) = flight.as_mut()
        else {
            return;
        };
        let times = (now, *end_us, now >= end_us.saturating_add(wait));
        let ended = match stage {
            Stage::Invalidate {
                key,
                high,
                sent,
                due_us,
            } => invalidating(client, (key, *high, plant.high_past), (sent, due_us), times),
            Stage::Fill {
                class,
                body,
                put,
                prepared,
                next,
            } => filling(
                client,
                *request,
                (*class, body),
                (put, prepared, next),
                times,
            )
            .inspect(|_| retiring.extend(put.map(|id| (id, true)))),
            Stage::Get {
                class,
                get,
                bytes,
                ordered,
            } => getting(client, *request, *class, (get, bytes, ordered), times).map(
                |(outcome, hit)| {
                    retiring.extend(get.map(|id| (id, false)));
                    *verified = hit;
                    outcome
                },
            ),
        };
        if let Some(outcome) = ended {
            self.end(outcome);
        }
    }
}

type Times = (u64, u64, bool);
type Wired<'m> = Client<'m, LinkEnd<'m>>;

fn invalidating(
    client: &mut Wired<'_>,
    (key, high, past): (&[u8; 32], u64, u64),
    (sent, due_us): (&mut Vec<u64>, &mut u64),
    (now, end_us, _): Times,
) -> Option<Outcome> {
    if now >= end_us {
        return Some(Outcome::Error);
    }
    if now < *due_us {
        return None;
    }
    *due_us = now.saturating_add(RESEND_US);
    match client.invalidate(*key, 1, high.saturating_add(past)) {
        Ok(request) => {
            sent.push(request);
            None
        }
        Err(PutRefused::Interval) => Some(Outcome::Error),
        Err(PutRefused::NoSession | PutRefused::RequestPressure | PutRefused::Unrouted) => None,
    }
}

fn lengths(class: Class) -> Option<(u32, u32)> {
    Some((
        u32::try_from(class.metadata).ok()?,
        u32::try_from(class.body).ok()?,
    ))
}

fn filling(
    client: &mut Wired<'_>,
    request: Request,
    (class, body): (Class, &[u8]),
    (put, prepared, next): (&mut Option<RequestId>, &mut bool, &mut u32),
    (now, end_us, late): Times,
) -> Option<Outcome> {
    let Some(id) = *put else {
        if now >= end_us {
            return Some(Outcome::Error);
        }
        let version = CacheVersion(request.version);
        *put = (client.put(key_bytes(request.key), version, now, end_us - now)).ok();
        return None;
    };
    if let Some(outcome) = client.put_outcome(id) {
        return Some(uploaded(outcome));
    }
    if late {
        client.cancel(id);
        return Some(Outcome::Error);
    }
    if !*prepared {
        let Some((metadata, length)) = lengths(class) else {
            client.cancel(id);
            return Some(Outcome::Error);
        };
        match client.prepare(id, metadata, length, TTL_MS) {
            Ok(()) => *prepared = true,
            Err(PrepareRefused::Phase) => return None,
            Err(PrepareRefused::Mismatch | PrepareRefused::Ttl) => {
                client.cancel(id);
                return Some(Outcome::Error);
            }
        }
    }
    match supplied(client, id, body, next) {
        true => None,
        false => {
            client.cancel(id);
            Some(Outcome::Error)
        }
    }
}

fn supplied(client: &mut Wired<'_>, id: RequestId, body: &[u8], next: &mut u32) -> bool {
    let fragment = FRAGMENT_LEN as usize;
    for _ in 0..=SOURCES {
        let from = (*next as usize).saturating_mul(fragment);
        if from >= body.len() {
            return true;
        }
        let to = from.saturating_add(fragment).min(body.len());
        match client.supply(id, *next, &body[from..to]) {
            Ok(_) | Err(SupplyRefused::Index) => *next = next.saturating_add(1),
            Err(SupplyRefused::Prefix(wanted)) if wanted != *next => *next = wanted,
            Err(SupplyRefused::NotReady | SupplyRefused::Slots | SupplyRefused::Prefix(_)) => {
                return true;
            }
            Err(SupplyRefused::Length) => return false,
        }
    }
    true
}

fn taken(client: &mut Wired<'_>, id: RequestId, bytes: &mut Vec<u8>, ordered: &mut bool) {
    while let Some(fragment) = client.take(id) {
        match fragment.offset() == bytes.len() as u64 {
            true => bytes.extend_from_slice(fragment.bytes()),
            false => *ordered = false,
        }
    }
}

fn getting(
    client: &mut Wired<'_>,
    request: Request,
    class: Class,
    (get, bytes, ordered): (&mut Option<RequestId>, &mut Vec<u8>, &mut bool),
    (now, end_us, late): Times,
) -> Option<(Outcome, Option<Verified>)> {
    let Some(id) = *get else {
        if now >= end_us {
            return Some((Outcome::Error, None));
        }
        let Some((metadata, body)) = lengths(class) else {
            return Some((Outcome::Error, None));
        };
        *get = (client.get(key_bytes(request.key), metadata, body, now, end_us - now)).ok();
        return None;
    };
    taken(client, id, bytes, ordered);
    let Some(fetched_as) = client.outcome(id) else {
        if late {
            client.cancel(id);
            return Some((Outcome::Error, None));
        }
        return None;
    };
    taken(client, id, bytes, ordered);
    let outcome = fetched(fetched_as, *ordered);
    let hit = (outcome == Outcome::Hit).then(|| Verified {
        version: 0,
        bytes: std::mem::take(bytes),
    });
    Some((outcome, hit))
}

pub(super) fn uploaded(outcome: UploadOutcome) -> Outcome {
    match outcome {
        UploadOutcome::Published => Outcome::Acked,
        UploadOutcome::Failed(_) => Outcome::Refused,
        UploadOutcome::NotStarted | UploadOutcome::Unknown => Outcome::Error,
    }
}

pub(super) fn fetched(outcome: Fetched, ordered: bool) -> Outcome {
    match outcome {
        Fetched::Complete if ordered => Outcome::Hit,
        Fetched::Missing => Outcome::Miss,
        _ => Outcome::Error,
    }
}

impl Ops for Wire<'_, '_> {
    fn start(&mut self, id: u64, request: Request) -> Option<Outcome> {
        if self.flight.is_some() || self.ended.is_some() {
            return Some(Outcome::Error);
        }
        self.verified = None;
        let end_us = (self.now_us).saturating_add(self.plant.wait_us.unwrap_or(WAIT_US));
        let stage = match (request.op, self.classes.get(request.class).copied()) {
            (Op::Invalidate, _) => Stage::Invalidate {
                key: key_bytes(request.key),
                high: request.version,
                sent: Vec::new(),
                due_us: self.now_us,
            },
            (Op::Fill, Some(class)) => Stage::Fill {
                class,
                body: content(self.seed, request.key, request.version, class.staged()),
                put: None,
                prepared: false,
                next: 0,
            },
            (Op::Get, Some(class)) => Stage::Get {
                class,
                get: None,
                bytes: Vec::new(),
                ordered: true,
            },
            (Op::Fill | Op::Get, None) => {
                self.ended = Some((id, Outcome::Error));
                return None;
            }
        };
        self.flight = Some(Flight {
            id,
            request,
            end_us,
            stage,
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
