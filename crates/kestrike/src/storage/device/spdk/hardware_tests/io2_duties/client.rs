//! The client that sends a tape's requests to a tenure's owner: the product's wire client over the client's end of the
//! owner's memory link, with a flight for each request that is sent and not yet answered. It lives on the owner's thread,
//! where the tenure's watch turns it.
//!
//! Invariants:
//!
//! - BY-DATAGRAM: a get is the product client's `get`, and a fill its `put`, `prepare` and `supply`. A request reaches the
//!   owner as frames over the link, and the client holds nothing by which it could call the storage.
//! - ACKED-BY-OWNER: a fill ends `Acked` only where the product's client decides that it published, which it does on the
//!   owner's `PutResult` frame alone.
//! - EXACT-BYTES: a get ends `Hit` only where it ended complete and the fragments that it handed out are, in order and to
//!   the last byte, the object that the request names, under that object's split into metadata and body. A get that ended
//!   complete with anything else ends `Mismatched` over this tree's cell.
//! - DECIDED: each flight ends once, [`WAIT_US`] behind its start at the latest where the client is turned then. The
//!   product's client decides a request that it took by that deadline, and one that it had no room for until then ends as
//!   an error.

use std::cell::RefCell;
use std::num::NonZeroU32;
use std::rc::Rc;
use std::sync::Arc;

use super::super::cell::ops::{Class, Op, Outcome, Pattern, Request, content, key_bytes};
use super::super::cell::owner::Cut;
use super::host_form;
use crate::net::link::{LinkEnd, Net};
use crate::net::owner_tests::{OWNER, PRINCIPALS, configured_client, packet_arena};
use crate::net::{
    Client, ClientConfig, FRAGMENT_LEN, FetchConfig, GetRefused, Outcome as Fetched, OwnerConfig,
    PacketPool, PutRefused, Releases, RequestId, SessionState, ShardRoutes, SupplyRefused,
    UploadConfig, UploadOutcome,
};
use crate::storage::owner_fixture::{TestPlatform, arena};
use crate::storage::{BufferArena, CacheVersion, EngineBudget, PoolKind, contain};

/// Datagrams that one poll of the client receives at most, and request frames that it stages at most.
const BATCH: u32 = 8;
const PACKET_LEN: u32 = 16_384;
/// The deadline of a request, in microseconds behind its flight's start: the longest that the owner's endpoint keeps a
/// request, which cuts a longer wait of a client to its own. A request that the owner still works on is therefore ended
/// by the owner's word where it has one. A stall of the owner's thread is one of the client's as well, so a stall past
/// this ends every flight that stands as failed.
pub(super) const WAIT_US: u64 = OWNER.serve.max_wait_us;
/// A fill's time to live, about 49.7 days, so no object of a tape expires while the tape plays.
const TTL_MS: u32 = u32::MAX;

/// The product's client over the client's end of the link.
type Wire<'m> = Client<'m, LinkEnd<'m>>;

/// The configuration of a client that fills the session which `owner` admits: its slots and its window are the owner's.
/// Its receive boxes back a whole window for each of those slots, so a get of an admitted slot never waits for one.
///
/// The two ladders end a request whose owner answers nothing. A get is resent 30 times, behind a first wait of 3 ms that
/// doubles to 24 ms, which comes to 693 ms, and a fill's control frame 20 times, each 3 ms behind the last. A resend falls
/// due once a poll at most, and each poll of this client follows one of the owner on the same thread, so no stall of that
/// thread spends a ladder. The session's opening gives up behind 50 resends 20 ms apart.
fn config(owner: &OwnerConfig) -> ClientConfig {
    ClientConfig {
        endpoint: owner.endpoint,
        principal: PRINCIPALS[0],
        caps: owner.caps,
        fetch: FetchConfig {
            retry_us: 3_000,
            attempts: 30,
            window: owner.caps.window,
            boxes: owner.caps.slots * owner.caps.window,
        },
        upload: UploadConfig {
            retry_us: 3_000,
            attempts: 20,
        },
        bootstrap_retry_us: 20_000,
        bootstrap_attempts: 50,
        batch: BATCH,
    }
}

/// What a client borrows for its life.
pub(super) struct Memory {
    config: ClientConfig,
    packets: BufferArena<TestPlatform>,
    /// One source buffer for each fragment that the owner grants a PUT ahead of its receipt, for all PUTs that it admits.
    sources: BufferArena<TestPlatform>,
    releases: Releases,
}

impl Memory {
    /// The memory of a client of the owner that `owner` configures.
    ///
    /// # Errors
    ///
    /// The cut names an arena that does not map, or the refused release board.
    pub(super) fn new(owner: &OwnerConfig) -> Result<Self, Cut> {
        let config = config(owner);
        let releases = Releases::new(config.caps.slots, &mut EngineBudget::unlimited())
            .map_err(|error| Cut::new(format!("client: releases {error:?}")))?;
        // The fixtures' arenas panic where they do not map.
        contain(|| Self {
            packets: packet_arena(config.fetch.boxes + BATCH, PACKET_LEN),
            sources: arena(owner.put.puts * owner.put.window),
            releases,
            config,
        })
        .map_err(|_| Cut::new("client: an arena does not map"))
    }

    /// The client's receive pool, which keeps one batch from its data.
    pub(super) fn pool(&self) -> Result<PacketPool<'_>, Cut> {
        PacketPool::new(&self.packets, PoolKind::PacketReceive, BATCH)
            .map_err(|error| Cut::new(format!("client: packets {error:?}")))
    }
}

/// The objects that a tape's requests name: the bytes of each are the cell's pattern of the tape's seed, the key and the
/// version, at the lengths of the class that the request names.
#[derive(Clone, Copy)]
pub(super) struct Objects<'c> {
    pub(super) seed: u64,
    pub(super) classes: &'c [Class],
}

/// One request of the client, from its start to the read of its end.
pub(super) struct Flight {
    /// The instant at which the tape asks for the request, on the clock of its starter.
    pub(super) intended_us: u64,
    pub(super) start_us: u64,
    pub(super) request: Request,
    pub(super) class: Class,
    /// The product client's handle, from the turn in which it had room for the request.
    id: Option<RequestId>,
    doing: Doing,
}

enum Doing {
    Get {
        /// The largest metadata and the largest body that the get takes, those of the tape's classes.
        caps: (u32, u32),
        /// The object's bytes behind those that the get handed out.
        rest: Pattern,
        taken: usize,
        /// Whether each fragment so far is the object's.
        exact: bool,
    },
    Fill {
        bytes: Vec<u8>,
        prepared: bool,
        /// The least fragment that the product's client has not taken a copy of.
        next: u32,
    },
}

impl Flight {
    /// Hands the request to the product's client, which refuses it where its slots or its boxes are taken: by requests
    /// that ended and whose slots a later turn frees. The flight is then offered again at the next turn.
    fn offered(&mut self, client: &mut Wire<'_>, now_us: u64) -> Result<(), Cut> {
        let key = key_bytes(self.request.key);
        let left_us = (self.start_us + WAIT_US).saturating_sub(now_us);
        let taken = match &self.doing {
            _ if self.id.is_some() => return Ok(()),
            Doing::Get { caps, .. } => {
                let get = client.get(key, caps.0, caps.1, now_us, left_us);
                get.map_err(|refused| {
                    let full = [GetRefused::ReceivePressure, GetRefused::RequestPressure];
                    (full.contains(&refused), format!("{refused:?}"))
                })
            }
            Doing::Fill { .. } => {
                let version = CacheVersion(self.request.version);
                let put = client.put(key, version, now_us, left_us);
                put.map_err(|refused| {
                    let full = refused == PutRefused::RequestPressure;
                    (full, format!("{refused:?}"))
                })
            }
        };
        match taken {
            Ok(id) => self.id = Some(id),
            Err((true, _)) => {}
            Err((false, why)) => return Err(Cut::new(format!("client: a request, {why}"))),
        }
        Ok(())
    }

    /// Moves the request on by what the client's last poll brought, and returns its end once the client reads one.
    fn moved(&mut self, client: &mut Wire<'_>, now_us: u64) -> Option<Outcome> {
        let Some(id) = self.id else {
            return (now_us >= self.start_us + WAIT_US).then_some(Outcome::Error);
        };
        let class = self.class;
        match &mut self.doing {
            Doing::Get {
                rest, taken, exact, ..
            } => {
                while let Some(fragment) = client.take(id) {
                    let split = fragment.manifest();
                    let split = (split.metadata_len as usize, split.body_len as usize);
                    *exact &= split == (class.metadata, class.body);
                    *exact &= rest.matches(fragment.bytes());
                    *taken += fragment.bytes().len();
                }
                let whole = *exact && *taken == class.staged();
                client.outcome(id).map(|outcome| fetched(outcome, whole))
            }
            Doing::Fill {
                bytes,
                prepared,
                next,
            } => {
                if let Some(outcome) = client.put_outcome(id) {
                    return Some(uploaded(outcome));
                }
                if !*prepared {
                    // Refused until the owner's authority for the fill is in.
                    let (metadata, body) = (class.metadata as u32, class.body as u32);
                    *prepared = client.prepare(id, metadata, body, TTL_MS).is_ok();
                }
                supplied(client, id, bytes, next);
                None
            }
        }
    }
}

/// Copies the fragments of `bytes` from `next` on into the client's source slots, until it refuses one: ahead of the
/// owner's READY, and where all slots are taken. The last free slot goes to the least fragment that the owner still
/// waits for, which the refusal of another one names.
fn supplied(client: &mut Wire<'_>, id: RequestId, bytes: &[u8], next: &mut u32) {
    let fragment = FRAGMENT_LEN as usize;
    while let Some(rest) = bytes.get(*next as usize * fragment..)
        && !rest.is_empty()
    {
        match client.supply(id, *next, &rest[..rest.len().min(fragment)]) {
            // An index that the client holds, or that the owner has receipted, needs no copy.
            Ok(_) | Err(SupplyRefused::Index) => *next += 1,
            Err(SupplyRefused::Prefix(wanted)) if wanted != *next => *next = wanted,
            Err(_) => return,
        }
    }
}

/// The cell's outcome of a get that the product's client ended as `outcome`, where `whole` says that it handed out the
/// named object's bytes to the last one. A get that ended behind handed-out bytes failed, whatever its status.
pub(super) fn fetched(outcome: Fetched, whole: bool) -> Outcome {
    match outcome {
        Fetched::Complete if whole => Outcome::Hit,
        Fetched::Complete => host_form::mismatched(),
        Fetched::Missing => Outcome::Miss,
        Fetched::Pressure(_) => Outcome::Refused,
        Fetched::Failed(_) | Fetched::Incomplete(_) => Outcome::Error,
    }
}

/// The cell's outcome of a fill that the product's client decided as `outcome`. The owner's status for a fill that did
/// not publish is a refusal, and a fill whose end no word of the owner settled failed.
pub(super) fn uploaded(outcome: UploadOutcome) -> Outcome {
    match outcome {
        UploadOutcome::Published => Outcome::Acked,
        UploadOutcome::Failed(_) => Outcome::Refused,
        UploadOutcome::NotStarted | UploadOutcome::Unknown => Outcome::Error,
    }
}

/// The product's client with one session to the owner at the far end of its link.
pub(super) struct TapeClient<'m> {
    client: Wire<'m>,
    /// The link's state, by which a case reads the datagrams that stand in it.
    pub(super) net: Rc<RefCell<Net<'m>>>,
    flights: Vec<Flight>,
    /// Requests that ended and whose slots the product's client has not freed.
    ended: Vec<RequestId>,
}

impl<'m> TapeClient<'m> {
    /// A client over `link`, idle until its first [`turn`](Self::turn).
    ///
    /// # Errors
    ///
    /// The cut names the refused routes or sources, or an initialization that panicked, as the fixture's does where the
    /// product's client refuses it.
    pub(super) fn new(
        (memory, pool): (&'m Memory, &'m PacketPool<'m>),
        (link, net): (LinkEnd<'m>, Rc<RefCell<Net<'m>>>),
    ) -> Result<Self, Cut> {
        let mut budget = EngineBudget::unlimited();
        let routes = ShardRoutes::new(NonZeroU32::MIN, &mut budget)
            .map_err(|error| Cut::new(format!("client: routes {error:?}")))?;
        let count = memory.sources.config().pool(PoolKind::ReadResponse).count;
        let sources = crate::net::sources(&memory.sources, count, &mut budget)
            .map_err(|error| Cut::new(format!("client: sources {error:?}")))?;
        let nonce = |bytes: &mut [u8; 16]| {
            *bytes = crate::net::boot_nonce()?;
            Ok(())
        };
        let (config, releases, routes) = (memory.config, &memory.releases, Arc::new(routes));
        contain(|| configured_client(0, config, pool, releases, link, sources, nonce, routes))
            .map(|client| Self {
                client,
                net,
                flights: Vec::new(),
                ended: Vec::new(),
            })
            .map_err(|_| Cut::new("client: the initialization panicked"))
    }

    /// Whether the client's session stands, so that the owner takes its requests.
    pub(super) fn ready(&self) -> bool {
        self.client.state() == SessionState::Active
    }

    /// The flights that stand: requests started whose end no turn has handed out.
    pub(super) fn in_flight(&self) -> usize {
        self.flights.len()
    }

    /// Starts a flight for `request` of one of `objects`, asked for at `intended_us` and started at `start_us`, a reading
    /// of the clock that the turns take. The next turn sends it.
    ///
    /// # Errors
    ///
    /// The cut names a request of no class, or an invalidation, which no tape holds.
    pub(super) fn start(
        &mut self,
        (intended_us, start_us): (u64, u64),
        request: Request,
        objects: Objects<'_>,
    ) -> Result<(), Cut> {
        let Request {
            op,
            key,
            version,
            class,
        } = request;
        let Some(&class) = objects.classes.get(class) else {
            return Err(Cut::new(format!("client: key {key} names no class")));
        };
        let doing = match op {
            Op::Get => {
                let largest = |bytes: fn(&Class) -> usize| objects.classes.iter().map(bytes).max();
                let metadata = largest(|class| class.metadata).unwrap_or(0) as u32;
                let body = largest(|class| class.body).unwrap_or(0) as u32;
                Doing::Get {
                    caps: (metadata, body),
                    rest: Pattern::new(objects.seed, key, version),
                    taken: 0,
                    exact: true,
                }
            }
            Op::Fill => Doing::Fill {
                bytes: content(objects.seed, key, version, class.staged()),
                prepared: false,
                next: 0,
            },
            Op::Invalidate => return Err(Cut::new("client: a tape holds no invalidation")),
        };
        self.flights.push(Flight {
            intended_us,
            start_us,
            request,
            class,
            id: None,
            doing,
        });
        Ok(())
    }

    /// One turn of the client at `now_us`, a reading of one clock that never goes back over the client's life. The first
    /// turn asks for the session. Each turn sends what stands to be sent, takes one batch from the link, and calls `ended`
    /// for each flight that this batch or its deadline ended, directly behind the read of that end.
    ///
    /// # Errors
    ///
    /// The cut names a link that failed, a session that the owner did not open or that is gone, or is `ended`'s own.
    pub(super) fn turn(
        &mut self,
        now_us: u64,
        ended: &mut dyn FnMut(Flight, Outcome) -> Result<(), Cut>,
    ) -> Result<(), Cut> {
        let client = &mut self.client;
        if client.state() == SessionState::Idle {
            client.session(now_us);
        }
        // A fill of unknown end keeps its slot until it is abandoned.
        (self.ended).retain(|&id| {
            client.abandon(id);
            !client.retire(id)
        });
        for flight in &mut self.flights {
            flight.offered(client, now_us)?;
        }
        if let Some(error) = client.poll(now_us).failed {
            return Err(Cut::new(format!("client: the link failed, {error:?}")));
        }
        if client.state() == SessionState::Failed {
            return Err(Cut::new("client: no session"));
        }
        let mut at = 0;
        while let Some(flight) = self.flights.get_mut(at) {
            match flight.moved(client, now_us) {
                None => at += 1,
                Some(outcome) => {
                    let flight = self.flights.remove(at);
                    self.ended.extend(flight.id);
                    ended(flight, outcome)?;
                }
            }
        }
        Ok(())
    }
}
