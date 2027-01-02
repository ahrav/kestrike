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
//!   complete with anything else ends `Mismatched` over this tree's cell, and so does one that ended otherwise behind a
//!   byte that is not the object's. A get's request names no version, so the bytes alone tell the named version from
//!   another one. They do for each object of eight bytes or more: under one seed and one key the pattern's first word is a
//!   one-to-one function of the version. A class of fewer bytes starts no flight.
//! - ONE-SEED: two seeds can give two versions of a key the same bytes, to the last one. So the seed of the first flight is
//!   the client's for its life, and a flight under another one is a cut. No object outlives that life at the owner: a tenure
//!   makes its store, its storage and its one client anew, and no request reaches the owner but through that client.
//! - DECIDED: each flight ends once, at the latest in the first turn that opens the owner's longest wait behind the
//!   flight's own start or later and that no cut ends ahead of it. Each turn whose poll finds the link failed is a cut, and
//!   so is each turn behind an opening of the session that failed: no such turn polls, so an answer of the owner that comes
//!   late opens no session. So is each turn up to the deadline of a request that the
//!   client refuses for good. A turn fixes the end of each flight that its poll ended, with the reading behind that poll,
//!   ahead of the first cut that can follow, the one that names a failed call of that same poll among them: a poll takes
//!   its batch from the link ahead of its sends, so a send can fail behind an answer. The ends that a cut keeps a turn from
//!   handing out go to the next turn that no cut ends ahead of them, as they were fixed.
//!   A turn whose second reading fails has no time for what its poll read, so each such end is an error at the
//!   reading that opened the turn. The product's client expires a get that is undecided at the reading that opens a turn, so
//!   a get that it read whole in a turn opened ahead of the deadline is a hit, also where that turn's poll returned behind
//!   the deadline or a later turn hands the get out. A fill is held to the reading that ends its sample: at its deadline
//!   or behind it the fill ends as an error, though the owner can have published it. So does a request that the client
//!   took no slot for until then.
//! - ONE-CLOCK: each reading that a turn and its caller take of the clock stands at or behind the one before it, over the
//!   client's life. The start of a flight and the begin of a tape are such readings. A clock that goes back or does not read
//!   is a cut.

use std::cell::RefCell;
use std::fmt::Debug;
use std::num::NonZeroU32;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use super::super::cell::ops::{Class, Op, Outcome, Pattern, Request, content, key_bytes};
use super::super::cell::owner::Cut;
use crate::entropy::os_entropy;
use crate::net::link::{LinkEnd, Net};
use crate::net::owner_tests::{PRINCIPALS, configured_client, packet_arena};
use crate::net::{
    Caps, Client, ClientConfig, FRAGMENT_LEN, FetchConfig, FragmentGeometry, GetRefused,
    MAX_WINDOW, Outcome as Fetched, OwnerConfig, PacketPool, PrepareRefused, PutRefused, Releases,
    RequestId, SessionState, ShardRoutes, Status, SupplyRefused, UploadConfig, UploadOutcome,
};
use crate::storage::owner_fixture::{TestPlatform, arena};
use crate::storage::{BufferArena, CacheVersion, EXTENT_PAYLOAD, EngineBudget, PoolKind, contain};

/// The bytes of a receive buffer at the client's end of the link, the length that the tenure gives the owner's end.
const PACKET_LEN: u32 = 16_384;
/// A fill's time to live, about 49.7 days. An object expires for a tape only where its get comes that long behind its fill:
/// nothing here holds a tape's offsets under it.
const TTL_MS: u32 = u32::MAX;
/// The least bytes of an object: one word of the cell's pattern, which no two versions of a key share.
const LEAST: usize = size_of::<u64>();
/// The fragments of a largest object, and one more, since an object whose first fragment is short can take one more.
const FRAGMENTS: u32 = (EXTENT_PAYLOAD / FRAGMENT_LEN as u64) as u32 + 1;
/// The most source buffers that the product's client numbers.
const SOURCES: u32 = 1 << 16;
/// The clients that this process made so far, which numbers the next one.
static MADE: AtomicU64 = AtomicU64::new(0);

/// The product's client over the client's end of the link.
type Wire<'m> = Client<'m, LinkEnd<'m>>;

/// The configuration of a client of the session which `owner` admits. Its window is the owner's. Its slots, within the
/// owner's, are one for each of `places`, the most flights that a front takes, and two more for requests that ended and whose
/// slots a later turn frees. Its receive boxes back a whole window for each slot,
/// so a get of an admitted slot never waits for one. Its batch is the owner's, so one poll of it receives all that one poll
/// of the owner sent into an empty link.
///
/// A get whose owner answers nothing is resent 30 times, behind a first wait of 3 ms that doubles to 24 ms, and then ends
/// as failed. Those waits come to 693 ms where each poll is on time. A fill's control frame is resent each 3 ms up to the
/// request's deadline, since the owner can hold a fill in silence until then, while the fill waits for a free run, a write
/// command or a buffer. Its resends are those that fall due ahead of the owner's longest wait, and none at its end, where
/// the fill's deadline comes first.
/// The owner can also answer a repeated PREPARE with its authority while it claims, places or primes the fill, and the
/// count of the resends starts anew there. No outcome rests on such an answer. A resend falls due its whole wait behind the one ahead of
/// it and once a poll at most, so a stall of the owner's thread spends one resend of a ladder in the poll behind it, and a
/// further poll spends one only behind a further wait.
/// The session's opening gives up behind 50 resends 20 ms apart.
///
/// # Errors
///
/// The cut comes ahead of any arena. It names a wait of the owner with more resends of a fill than the product's client
/// counts, whose fills would else end ahead of their deadline, or a client of no slot or no window, of more slots than it
/// numbers source buffers for, of a longer window than the wire has, or of more receive boxes than it numbers.
pub(super) fn config(owner: &OwnerConfig, places: u32) -> Result<ClientConfig, Cut> {
    let (retry_us, window, wait_us) = (3_000, owner.caps.window, owner.serve.max_wait_us);
    let slots = owner.caps.slots.min(places.saturating_add(2));
    let attempts = u32::try_from(wait_us.saturating_sub(1) / retry_us)
        .map_err(|_| Cut::new(format!("client: {wait_us} us of resends of a fill")))?;
    let fits = (1..=SOURCES / FRAGMENTS).contains(&slots) && (1..=MAX_WINDOW).contains(&window);
    let boxes = fits.then(|| slots * window);
    let boxes = boxes.filter(|boxes| boxes.checked_add(owner.batch).is_some());
    let boxes = boxes.ok_or_else(|| {
        Cut::new(format!(
            "client: the buffers of {slots} slots of {window} fragments"
        ))
    })?;
    Ok(ClientConfig {
        endpoint: owner.endpoint,
        principal: PRINCIPALS[0],
        caps: Caps { slots, window },
        fetch: FetchConfig {
            retry_us,
            attempts: 30,
            window,
            boxes,
        },
        upload: UploadConfig { retry_us, attempts },
        bootstrap_retry_us: 20_000,
        bootstrap_attempts: 50,
        batch: owner.batch,
    })
}

/// Whether no flight takes an object of `class`, for which [`TapeClient::start`] cuts. The wire's
/// lengths, a fill's allocation and the source buffers each rest on the bound of one extent, a sample states its class's
/// body, which the samples' reader refuses at 0, and a hit rests on bytes that name their version.
pub(super) fn unfit(class: &Class) -> bool {
    class.body == 0 || class.staged() < LEAST || class.staged() as u64 > EXTENT_PAYLOAD
}

/// The client's share of the places that `owner` has for live PUTs, the most flights that a front keeps over the client,
/// since each flight can be a fill. The fixture's endpoint counts every PUT as a large one and gives its one client all of
/// them. Where an endpoint sorts its PUTs into two classes, the share is the lesser of the client's two, since a fill of
/// either class can come.
pub(super) fn places(owner: &OwnerConfig) -> u32 {
    let put = &owner.put;
    match put.small_puts {
        0 => put.peer_puts,
        _ => (put.peer_small_puts).min(put.peer_puts.saturating_sub(put.peer_small_puts)),
    }
}

/// The largest metadata and the largest body of `classes`, which two classes can hold.
fn caps(classes: &[Class]) -> (usize, usize) {
    let largest = |bytes: fn(&Class) -> usize| classes.iter().map(bytes).max().unwrap_or(0);
    (largest(|class| class.metadata), largest(|class| class.body))
}

/// What a client borrows for its life.
pub(super) struct Memory {
    config: ClientConfig,
    packets: BufferArena<TestPlatform>,
    /// A source buffer for each of [`FRAGMENTS`], for each request slot: a fill's fragments are all copied once the product's
    /// client takes them, ahead of the grants that send them, and no fill waits for another one's buffers. The client takes
    /// them behind the owner's READY, and the one fragment of a small fill ahead of it where the session offers that.
    sources: BufferArena<TestPlatform>,
    releases: Releases,
    /// The most flights that a front keeps over the client, which [`TapeClient::places`] hands on. The client itself takes as
    /// many flights as its callers start.
    places: u32,
    /// The owner's longest wait, which [`TapeClient`] holds each flight to.
    wait_us: u64,
}

impl Memory {
    /// The memory of a client of the owner that `owner` configures, the endpoint of a fixture's owner, which has a place for
    /// each fill of as many flights as [`places`] counts.
    ///
    /// # Errors
    ///
    /// The cut is that of [`config`], or it names an arena that does not map or the refused release board.
    pub(super) fn new(owner: &OwnerConfig) -> Result<Self, Cut> {
        let places = places(owner);
        let config = config(owner, places)?;
        let releases = Releases::new(config.caps.slots, &mut EngineBudget::unlimited())
            .map_err(|error| Cut::new(format!("client: releases {error:?}")))?;
        // The fixtures' arenas panic where they do not map.
        contain(|| Self {
            packets: packet_arena(config.fetch.boxes + config.batch, PACKET_LEN),
            sources: arena(config.caps.slots * FRAGMENTS),
            releases,
            places,
            wait_us: owner.serve.max_wait_us,
            config,
        })
        .map_err(|_| Cut::new("client: an arena does not map"))
    }

    /// The client's receive pool, which keeps one batch from its data.
    pub(super) fn pool(&self) -> Result<PacketPool<'_>, Cut> {
        PacketPool::new(&self.packets, PoolKind::PacketReceive, self.config.batch)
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

/// What a get handed out so far, held to the object that its request names.
pub(super) struct Handed {
    class: Class,
    /// The object's bytes behind those handed out.
    rest: Pattern,
    taken: usize,
    /// Whether each fragment so far holds the object's bytes at its place.
    same: bool,
    /// Whether each fragment so far stands under the object's split into metadata and body.
    split: bool,
}

impl Handed {
    /// Nothing yet of the object that `request` names, an object of `class` under the tape's `seed`.
    pub(super) fn of(seed: u64, request: Request, class: Class) -> Self {
        Self {
            class,
            rest: Pattern::new(seed, request.key, request.version),
            taken: 0,
            same: true,
            split: true,
        }
    }

    /// Takes the next fragment, `bytes` of an object of `split` lengths of metadata and body.
    pub(super) fn take(&mut self, split: (usize, usize), bytes: &[u8]) {
        self.split &= split == (self.class.metadata, self.class.body);
        self.same &= self.rest.matches(bytes);
        self.taken += bytes.len();
    }

    /// Whether the object was handed out to its last byte and nothing else was.
    fn whole(&self) -> bool {
        self.same && self.split && self.taken == self.class.staged()
    }

    /// Whether a byte was handed out that the object does not hold at its place.
    fn other(&self) -> bool {
        !self.same || self.taken > self.class.staged()
    }
}

/// One request of the client, from its start to the read of its end.
pub(super) struct Flight {
    /// The instant at which the tape asks for the request, on the clock of its starter.
    pub(super) intended_us: u64,
    /// The start that is written to the request's sample: the reading of the turn in which the product's client took the
    /// request, which stands behind the generation of a fill's bytes. A request that it never took holds the reading of the
    /// flight's construction, which stands ahead of it.
    pub(super) start_us: u64,
    /// The owner's longest wait behind the flight's construction.
    deadline_us: u64,
    pub(super) request: Request,
    pub(super) class: Class,
    /// The product client's handle, from the turn in which it had room for the request.
    id: Option<RequestId>,
    /// The request's end and the reading that ends its sample, from the turn that read the end up to the one that hands it
    /// out.
    end: Option<(Outcome, u64)>,
    doing: Doing,
}

enum Doing {
    Get {
        /// The largest metadata and the largest body that the get takes, those of the tape's classes.
        caps: (u32, u32),
        handed: Handed,
    },
    Fill {
        bytes: Vec<u8>,
        prepared: bool,
        /// The least fragment that the product's client has not taken a copy of.
        next: u32,
    },
}

impl Flight {
    /// Hands the request to the product's client, once. A client whose slots are taken refuses it, and the flight is offered
    /// again at the next turn, up to its deadline. `held` and `slots` count the requests that the client holds and those that
    /// it can. Returns whether the client took the request here.
    ///
    /// # Errors
    ///
    /// The cut names a refusal for another cause than room, as one ahead of the session is, or that of [`waits`].
    fn offered(
        &mut self,
        client: &mut Wire<'_>,
        now_us: u64,
        (held, slots): (usize, usize),
    ) -> Result<bool, Cut> {
        if self.id.is_some() || self.end.is_some() || now_us >= self.deadline_us {
            return Ok(false);
        }
        let key = key_bytes(self.request.key);
        let left_us = self.deadline_us - now_us;
        let taken = match &self.doing {
            Doing::Get { caps, .. } => match client.get(key, caps.0, caps.1, now_us, left_us) {
                Err(refused @ (GetRefused::ReceivePressure | GetRefused::RequestPressure)) => {
                    return waits(&refused, (held, slots)).map(|()| false);
                }
                taken => taken.map_err(|refused| format!("{refused:?}")),
            },
            Doing::Fill { .. } => {
                let version = CacheVersion(self.request.version);
                match client.put(key, version, now_us, left_us) {
                    Err(refused @ PutRefused::RequestPressure) => {
                        return waits(&refused, (held, slots)).map(|()| false);
                    }
                    taken => taken.map_err(|refused| format!("{refused:?}")),
                }
            }
        };
        let id = taken.map_err(|why| Cut::new(format!("client: a request, {why}")))?;
        // The start that is written moves here from the flight's construction, past the generation of a fill's bytes.
        (self.id, self.start_us) = (Some(id), now_us);
        Ok(true)
    }

    /// Moves the request on by what the client's last poll brought, and returns its end once the client reads one. `end_us`
    /// is the reading behind that poll, which ends the request's sample.
    ///
    /// # Errors
    ///
    /// The cut names a fill's PREPARE or a fragment of it that the product's client refuses for good. No case can plant one
    /// in a turn: the product refuses a PREPARE so for a second shape or a time to live of 0, and a fragment for its length,
    /// and this function hands over one PREPARE a fill, under one constant, and the fragments that the product's own cut
    /// gives. [`prepares`] and [`offers`] hold which answers are cuts, and [`TapeClient::turn`] returns the first cut that
    /// comes from here.
    fn moved(&mut self, client: &mut Wire<'_>, end_us: u64) -> Result<Option<Outcome>, Cut> {
        let late = end_us >= self.deadline_us;
        let Some(id) = self.id else {
            return Ok(late.then_some(Outcome::Error));
        };
        let class = self.class;
        match &mut self.doing {
            Doing::Get { handed, .. } => {
                while let Some(fragment) = client.take(id) {
                    let split = fragment.manifest();
                    let split = (split.metadata_len as usize, split.body_len as usize);
                    handed.take(split, fragment.bytes());
                }
                let outcome = client.outcome(id);
                Ok(outcome.map(|outcome| fetched(outcome, handed)))
            }
            Doing::Fill {
                bytes,
                prepared,
                next,
            } => {
                if let Some(outcome) = client.put_outcome(id) {
                    // The product's client reads an answer ahead of its own deadlines, so a late one decides the fill
                    // there.
                    return Ok(Some(uploaded(outcome, late)));
                }
                if !*prepared {
                    let (metadata, body) = (class.metadata as u32, class.body as u32);
                    *prepared = prepares(client.prepare(id, metadata, body, TTL_MS))?;
                }
                supplied(client, id, bytes, next)?;
                Ok(None)
            }
        }
    }
}

/// Whether a flight that the product's client `refused` for want of room waits for a later turn. It does where the client
/// holds a request in each of its `slots`, by the count `held` of them, since the end of one makes room. The client answers
/// one refusal for taken slots and for wire IDs that are spent for its life, and each slot has its whole window of receive
/// boxes. So with a slot free the refusal is for good, whichever other requests stand.
///
/// # Errors
///
/// The cut names the refusal with a slot free, which each later turn would meet again.
pub(super) fn waits(refused: &dyn Debug, (held, slots): (usize, usize)) -> Result<(), Cut> {
    if held >= slots {
        return Ok(());
    }
    let why = format!("client: a request, {refused:?} with {held} of {slots} slots held");
    Err(Cut::new(why))
}

/// Whether the product's client has a fill's PREPARE, by its answer to one. It refuses one that comes ahead of the owner's
/// authority for the fill, and a later turn hands it over again. Where the session offers it, the client takes the PREPARE of
/// a fill of one fragment ahead of that authority.
///
/// # Errors
///
/// The cut names any other refusal, which each later turn would meet again.
pub(super) fn prepares(answer: Result<(), PrepareRefused>) -> Result<bool, Cut> {
    match answer {
        Ok(()) => Ok(true),
        Err(PrepareRefused::Phase) => Ok(false),
        Err(refused) => Err(Cut::new(format!("client: a fill's PREPARE, {refused:?}"))),
    }
}

/// The fragment that a fill offers behind the refusal of fragment `at`, or none for this turn: ahead of the owner's READY,
/// and where all source slots are taken. A fragment that the client holds, or that the owner has receipted, needs no copy.
/// The last free slot goes to the least fragment that the owner still waits for, which the refusal of another one names.
///
/// # Errors
///
/// The cut names a fragment of another length than the owner's READY gives it, which each later turn would offer again.
pub(super) fn offers(refused: SupplyRefused, at: u32) -> Result<Option<u32>, Cut> {
    match refused {
        SupplyRefused::Index => Ok(Some(at + 1)),
        SupplyRefused::Prefix(wanted) if wanted != at => Ok(Some(wanted)),
        SupplyRefused::Prefix(_) | SupplyRefused::NotReady | SupplyRefused::Slots => Ok(None),
        SupplyRefused::Length => Err(Cut::new("client: a fill's fragment, Length")),
    }
}

/// The bytes of fragment `index` of a fill of `len` bytes, and none behind the last one. There is none either while the
/// client may send no data of the fill. For most fills that lasts until the owner's READY, which names the length of the
/// first fragment, short where the owner writes the fill from its packets. A fill of one fragment that the session lets the
/// client send ahead has its cut without a READY. The product's client takes a fragment under that cut alone.
fn fragment(client: &Wire<'_>, fill: RequestId, index: u32, len: usize) -> Option<Range<usize>> {
    let (first, total) = (client.put_first(fill)?, len as u64);
    let held = u64::from(index) < FragmentGeometry::cut_fragments(first, total);
    let range = held.then(|| FragmentGeometry::cut_fragment(first, index, total))?;
    Some(range.start as usize..range.end as usize)
}

/// Copies the fragments of `bytes` from `next` on, as [`fragment`] cuts them, into the client's source slots, as far as
/// [`offers`] goes on behind a refusal. There is no fragment past the object's last one.
///
/// # Errors
///
/// The cut is that of [`offers`].
fn supplied(client: &mut Wire<'_>, id: RequestId, bytes: &[u8], next: &mut u32) -> Result<(), Cut> {
    while let Some(range) = fragment(client, id, *next, bytes.len()) {
        *next = match client.supply(id, *next, &bytes[range]) {
            Ok(_) => *next + 1,
            Err(refused) => match offers(refused, *next)? {
                Some(index) => index,
                None => break,
            },
        };
    }
    Ok(())
}

/// The cell's outcome of a get that the product's client ended as `outcome` and that `handed` out what it did. A get that
/// handed out a byte that is not the object's reads as one of other bytes, whatever ended it. One that ended with an error
/// status behind the object's own bytes failed, also where the same status ahead of any byte is a refusal.
pub(super) fn fetched(outcome: Fetched, handed: &Handed) -> Outcome {
    match outcome {
        Fetched::Complete if handed.whole() => Outcome::Hit,
        Fetched::Complete => Outcome::Mismatched,
        _ if handed.other() => Outcome::Mismatched,
        Fetched::Missing => Outcome::Miss,
        Fetched::Pressure(_) => Outcome::Refused,
        Fetched::Failed(_) | Fetched::Incomplete(_) => Outcome::Error,
    }
}

/// The cell's outcome of a fill that the product's client decided as `outcome`. A status by which the owner refuses a fill
/// for the moment is a refusal, and the same fill can pass later: another request holds what the fill needs, or the owner's
/// places, leases, slots or log have no room for it. Any other status is an error, and so is a fill whose end no word of
/// the owner settled. So is each one whose end was read `late`, at its deadline or behind it.
///
/// The owner answers `StoragePressure` for a payload with no room and for a device that failed the fill's writes alike, and
/// a client cannot tell them apart. Both read as a refusal.
pub(super) fn uploaded(outcome: UploadOutcome, late: bool) -> Outcome {
    match outcome {
        _ if late => Outcome::Error,
        UploadOutcome::Published => Outcome::Acked,
        UploadOutcome::Failed(
            Status::Contended
            | Status::InProgress
            | Status::LeasePressure
            | Status::ObjectPressure
            | Status::RequestPressure
            | Status::StoragePressure,
        ) => Outcome::Refused,
        UploadOutcome::Failed(_) | UploadOutcome::NotStarted | UploadOutcome::Unknown => {
            Outcome::Error
        }
    }
}

/// The product's client with one session to the owner at the far end of its link.
pub(super) struct TapeClient<'m> {
    client: Wire<'m>,
    /// The client's number among those that its process made, which no other one of them has.
    number: u64,
    /// The link's state, by which a case reads the datagrams that stand in it.
    pub(super) net: Rc<RefCell<Net<'m>>>,
    flights: Vec<Flight>,
    /// Requests that ended and whose slots the product's client has not freed.
    ended: Vec<RequestId>,
    /// The most flights that a front takes over this client: its share of the owner's places for live PUTs ([`places`]),
    /// since each flight can be a fill of any class, and the owner refuses one past the share. The fixture's endpoint gives
    /// its one client all of them, one for each request that the shape keeps in flight.
    pub(super) places: u32,
    /// The deadline of a request, in microseconds behind its flight's construction: the longest that the owner's endpoint
    /// keeps a request, which cuts a longer wait of a client to its own. A fill is held to it at the reading that ends its
    /// sample, and so is a get that the product's client has not taken. A get that it took is held to it at the reading that
    /// opens a turn alone, so one that completes in the poll of a turn that opened ahead of its deadline hits, however late
    /// the reading behind that poll is. A stall of the owner's thread is one of the client's as well. So a stall past this
    /// between two turns ends as failed each request that stands, but for one whose end a turn ahead of it read and a cut
    /// kept from being handed out.
    wait_us: u64,
    /// The requests that the product's client holds at once.
    slots: usize,
    /// The seed of the first flight, and so of each later one.
    seed: Option<u64>,
    /// The last reading of the clock.
    read_us: u64,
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
        let (config, releases, routes) = (memory.config, &memory.releases, Arc::new(routes));
        contain(|| configured_client(0, config, pool, releases, link, sources, os_entropy, routes))
            .map(|client| Self {
                client,
                number: MADE.fetch_add(1, Ordering::Relaxed),
                net,
                flights: Vec::new(),
                ended: Vec::new(),
                places: memory.places,
                wait_us: memory.wait_us,
                slots: config.caps.slots as usize,
                seed: None,
                read_us: 0,
            })
            .map_err(|_| Cut::new("client: the initialization panicked"))
    }

    /// The client's number, by which a front knows the client that it was made over from every other one of the process.
    pub(super) fn number(&self) -> u64 {
        self.number
    }

    /// A reading of `clock`, the one clock of the client's life. A reading that a caller took of that clock itself goes
    /// through here as well, as a `clock` that gives it.
    ///
    /// # Errors
    ///
    /// The cut names a clock that does not read, or that reads below the last reading.
    pub(super) fn read(&mut self, clock: &mut dyn FnMut() -> Option<u64>) -> Result<u64, Cut> {
        let at = clock().filter(|&at| at >= self.read_us);
        self.read_us = at.ok_or_else(|| Cut::new("clock"))?;
        Ok(self.read_us)
    }

    /// Whether the client's session opened. It says nothing of a session that is lost since.
    pub(super) fn ready(&self) -> bool {
        self.client.state() == SessionState::Active
    }

    /// Holds a turn to an opening that has not failed, ahead of its poll and behind it. The product's client takes the
    /// owner's answer to its last HELLO also behind a failed opening, and would go on to a session.
    ///
    /// # Errors
    ///
    /// The cut says that there is no session.
    fn unfailed(&self) -> Result<(), Cut> {
        match self.client.state() {
            SessionState::Failed => Err(Cut::new("client: no session")),
            _ => Ok(()),
        }
    }

    /// The flights that stand: requests started whose end no turn has handed out.
    pub(super) fn in_flight(&self) -> usize {
        self.flights.len()
    }

    /// The flights that hold a slot of the product's client.
    pub(super) fn admitted(&self) -> usize {
        let held = self.flights.iter().filter(|flight| flight.id.is_some());
        held.count()
    }

    /// Starts a flight for `request` of one of `objects`, asked for at `intended_us` and started at `start_us`, a reading
    /// of the clock that the turns take. It counts as the client's last one ([`read`](Self::read)).
    /// This is the flight's construction: its deadline counts from
    /// `start_us`, and the bytes of a fill are generated here, behind that reading. The turn in which the product's client
    /// has a slot for it writes its own reading over `start_us` as the start of the sample, so the interval from there holds
    /// no generation of those bytes. The request is sent there or in a later turn, once the client's batch has room. The
    /// caller starts a flight only while the client is [`ready`](Self::ready): one that stands ahead of the session cuts
    /// each turn up to its deadline, ahead of the frames that would open the session. The client holds as many flights as
    /// its caller starts, and those past its slots wait: a front bounds them, and the client does not.
    ///
    /// # Errors
    ///
    /// The cut names a request of no class, a class among the objects that has no body, holds fewer than eight bytes or
    /// passes one extent, an invalidation, which no tape holds,
    /// another seed than that of the client's first flight, a start below the client's last reading, or one whose deadline
    /// passes the clock's end. The client then holds no flight for the request.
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
        if objects.classes.iter().any(unfit) {
            let why =
                "client: a class has no body, is under 8 bytes or passes one extent's payload";
            return Err(Cut::new(why));
        }
        if let Some(seed) = self.seed.filter(|&seed| seed != objects.seed) {
            let other = objects.seed;
            let why = format!("client: key {key} under seed {other} and not the client's {seed}");
            return Err(Cut::new(why));
        }
        let start_us = self.read(&mut || Some(start_us))?;
        let deadline_us = start_us
            .checked_add(self.wait_us)
            .ok_or_else(|| Cut::new("client: a deadline past the clock"))?;
        let doing = match op {
            Op::Get => {
                let (metadata, body) = caps(objects.classes);
                Doing::Get {
                    caps: (metadata as u32, body as u32),
                    handed: Handed::of(objects.seed, request, class),
                }
            }
            Op::Fill => Doing::Fill {
                bytes: content(objects.seed, key, version, class.staged()),
                prepared: false,
                next: 0,
            },
            Op::Invalidate => return Err(Cut::new("client: a tape holds no invalidation")),
        };
        self.seed = Some(objects.seed);
        self.flights.push(Flight {
            intended_us,
            start_us,
            deadline_us,
            request,
            class,
            id: None,
            end: None,
            doing,
        });
        Ok(())
    }

    /// Gives up each flight that stands, whoever started it, for a caller that starts no more of them and turns the client on
    /// until it holds none. No request that has not left is sent from here on. A flight that the product's client has not
    /// taken ends as an error at the last reading. In the next turn a get that it took ends as an error, and so does a fill
    /// of which no turn has handed a frame to a send. A fill of which one has, also one that the link then refused, sends no
    /// more of its data, and the client asks the owner to cancel it. It ends by the owner's answer, which can still be that it
    /// published, or at its deadline. A later turn hands each such end out, and one that a turn has read already stays as it
    /// was read. That is no bounded flush: a turn that is a cut ahead of its hand-out hands out no end, and each turn over a
    /// link that stays failed, or behind an opening that failed, is such a cut, so there the count never falls. The caller
    /// leaves the client at such a cut. A cut that the caller's own `ended` returns in a turn comes behind the hand-out of
    /// that one end, whose flight the client counts no more.
    pub(super) fn withdraw(&mut self) {
        for flight in self
            .flights
            .iter_mut()
            .filter(|flight| flight.end.is_none())
        {
            match flight.id {
                Some(id) => self.client.cancel(id),
                None => flight.end = Some((Outcome::Error, self.read_us)),
            }
        }
    }

    /// One turn of the client. The first turn asks for the session. Each turn offers what stands to be sent, as far as the
    /// client's slots and its batch have room, and takes one batch from the link, in one poll of the product's client. It
    /// then calls `ended` for each flight that this batch or its deadline ended, with one reading of `clock` for all of
    /// them. An end that a cut kept an earlier turn from handing out comes among them, with that turn's reading. The reading
    /// stands directly behind the poll, ahead of each comparison and copy of a fragment and of each call of `ended`, and
    /// behind the timers and the sends of that same poll.
    ///
    /// # Errors
    ///
    /// The cut names a clock that [`read`](Self::read) refuses, a link that failed, a session that the owner did not
    /// open, or a request, a fill's PREPARE or a fragment that the product's client refused for good, or it is `ended`'s
    /// own. Where the poll ran, each end that it read is fixed ahead of the cut, for a later turn to hand out.
    pub(super) fn turn(
        &mut self,
        clock: &mut dyn FnMut() -> Option<u64>,
        ended: &mut dyn FnMut(Flight, Outcome, u64) -> Result<(), Cut>,
    ) -> Result<(), Cut> {
        let now_us = self.read(clock)?;
        self.unfailed()?;
        let client = &mut self.client;
        if client.state() == SessionState::Idle {
            client.session(now_us);
        }
        // A fill of unknown end keeps its slot until it is abandoned.
        (self.ended).retain(|&id| {
            client.abandon(id);
            !client.retire(id)
        });
        let taken = self.flights.iter().filter(|flight| flight.id.is_some());
        let mut held = self.ended.len() + taken.count();
        for flight in &mut self.flights {
            let taken = flight.offered(client, now_us, (held, self.slots))?;
            held += usize::from(taken);
        }
        let failed = client.poll(now_us).failed;
        let read = self.read(clock);
        let end_us = *read.as_ref().unwrap_or(&now_us);
        let mut cut = None;
        for flight in self
            .flights
            .iter_mut()
            .filter(|flight| flight.end.is_none())
        {
            match flight.moved(&mut self.client, end_us) {
                Ok(Some(_)) if read.is_err() => flight.end = Some((Outcome::Error, end_us)),
                Ok(end) => flight.end = end.map(|outcome| (outcome, end_us)),
                Err(refused) => cut = cut.or(Some(refused)),
            }
        }
        if let Some(error) = failed {
            return Err(Cut::new(format!("client: the link failed, {error:?}")));
        }
        self.unfailed()?;
        read?;
        if let Some(cut) = cut {
            return Err(cut);
        }
        let mut at = 0;
        while let Some(flight) = self.flights.get(at) {
            match flight.end {
                None => at += 1,
                Some((outcome, end_us)) => {
                    let flight = self.flights.remove(at);
                    self.ended.extend(flight.id);
                    ended(flight, outcome, end_us)?;
                }
            }
        }
        Ok(())
    }
}
