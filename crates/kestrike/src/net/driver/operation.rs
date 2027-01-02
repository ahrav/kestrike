//! One operation of the request driver: what it asks, its instants, the engine request it holds and its one terminal, with the handle that names it.
//!
//! How this module upholds the driver's invariants:
//!
//! - ONE TERMINAL: an operation holds its buffer exactly until its terminal is written, and the terminal takes the buffer, so a second ending finds no buffer and writes nothing. A terminal is taken at most once.
//! - DEADLINE FIRST: a turn at or after the deadline ends a pending operation and takes no ending from an engine result of that turn: `NotStarted` where it is a put the engine never admitted, of which no send call was offered a frame, and `Expired` otherwise; and a cancel of a get or an invalidate comes before any later result; a result the owner decided that the engine holds behind either, a get's or a put's that the owner settled `Published` or `Failed`, is dropped and reported to the driver, which counts it. A cancelled put the engine holds ends in the outcome the engine settles, or `Expired` where its deadline comes first.
//! - OFFERED ONCE: only an operation the engine has not admitted is offered, so the engine begins each put once and sends each INVALIDATE once. A waiting operation is offered to one endpoint of its slot at a time, and to a later one only past an endpoint whose engine refused it with nothing sent or that holds its slot's fault; a waiting get or put that such a refusal meets where it waited for the engine's room is also offered, once, to an earlier endpoint that holds the slot's route, as the router's module states; an operation an engine admitted is offered to no other endpoint. Nothing sent is the transport's word: where a transport reports no datagram taken for a post it may have placed, an INVALIDATE that waited for the engine's room at one endpoint may have reached that endpoint's owner and may be sent to a later endpoint of its slot as well. An invalidate is offered only while no sent invalidate of its key and interval holds it back, so the owner, which holds one asker for a key and an interval under a session, answers each: a pending one holds the next back until the slot's route has moved from its endpoint to another endpoint of the slot, behind which the next goes to another owner's session. A put the engine holds ends in the engine's outcome or `Expired`: the driver adds no `NotStarted` and no `Failed` of its own to it.
//! - ACKNOWLEDGED UNDER ITS SESSION: an invalidate keeps the request field its own engine call returned and the epoch of the session that sent its INVALIDATE, and only an INVALIDATED that names that request field with the invalidate's own key and interval, and whose record carries that epoch, acknowledges it. The driver's module text states why an acknowledgment belongs to that session and what an epoch tells apart. The engine admits an INVALIDATED only under the session that stands at its frame and hands it on with that session's epoch, so one admitted ahead of the READY of its poll came under the invalidate's own session and acknowledges, and one admitted behind a READY that replaced that session carries the replacing session's epoch, which inside one owner boot is another, so it acknowledges nothing and is counted as a late result. The order of a turn's passes stands: the turn that takes a later session's activating READY, which by EVERY ACTIVATION IS SEEN of the driver's invariants is the turn in which the driver sees that session's activation, matches its acknowledgments, then ends `Failed` every invalidate sent before it, then makes its offers, so no invalidate is pending under a session that became active after its own.
//! - An ended operation keeps its engine request until the engine retires it, and its entry is released only once the terminal was taken and the request retired.
//! - SHOWN TO THE POLICY BY THE REQUEST: what the session policy learns of a request comes from that request's own admission and ending, never from a count over the client's life or over a turn. An admission keeps the turn it happened in: its time, its session generation and the driver's count of the peer's datagrams, which are the datagrams the client's polls accepted, the poll report's `accepted`. The engine request's ending is read behind the terminal as well, which the deadline may write first, until the request retires, the turn's second read behind an unsent INVALIDATE among its reads, and counts only under the generation of its admission, never at the generation's last value, where sessions no longer differ by it. A sent invalidate that a withheld session ends reads that generation for what it shows, and no invalidate's terminal reads one. A put the engine ended `Unknown` is a candidate for silence only together with no datagram accepted since its admission, so an `Unknown` that the owner's own reply brought shows none, and a datagram the client dropped since the admission, whoever sent it, changes nothing: a healthy owner all of whose datagrams since the admission the client dropped reads as silent. A terminal's absent endpoint is never read as silence: under the generation of the request's admission, the engine's outcome and decider, whether the transport took the first GET frame of a get its wait or the caller's cancel ended, the engine's time of that cancel and of the first frame's take, and that count decide, and the terminal's endpoint never does. A session that a spent send sequence ended shows as the `NoSession` refusal of the next admission, or first as the ending of a get it held in flight. An invalidate that waits unoffered behind a sent one of its key and interval meets no engine call, so it shows no refusal until the turn that offers it.

use crate::net::client::{AdmissionRefusals, Client, GetRefused, Invalidated, PutRefused};
use crate::net::datagram::Datagrams;
use crate::net::fetch::{self, Decider};
use crate::net::frame::Status;
use crate::net::geometry::FragmentGeometry;
use crate::net::requests::RequestId;
use crate::net::serve::Manifest;
use crate::net::upload::{SupplyRefused, UploadOutcome};
use crate::storage::CacheVersion;

use super::gets::Gets;
use super::policy::Signal;
use super::stops::Room;
#[cfg(test)]
use crate::net::driver_tests::{Plant, planted};

/// How an operation ended, as the client observed it: an outcome names the reply or the local event that decided the operation at the client, and states no more of the owner's store than that. Each number is part of the interface: a caller hands an outcome on as a `u8`, and no number changes or names another ending later. 12 is the stop's and 13 the containment's, which a caller around the driver writes and the driver itself never does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Outcome {
    /// A get whose bytes arrived whole.
    Complete = 1,
    /// A get whose reply returned no live object: the owner's lookup missed, or the owner withheld the hit. It proves neither absence nor deletion.
    Missing = 2,
    /// A put the owner published.
    Published = 3,
    /// An invalidate that an INVALIDATED of the owner named by its request, key and interval, where the engine admitted that INVALIDATED under the epoch of the session that sent the INVALIDATE.
    Acknowledged = 4,
    /// A put no send call was offered a frame of.
    NotStarted = 5,
    /// A get that failed, with no byte; a put the owner settled as not published, by a conclusive refusal that reached the client and decided the put ahead of its deadline, where a refusal that comes late or is lost leaves the put `Expired` or `Unknown`; an invalidate sent and still pending in the turn that takes a later session's activating READY, whether that READY replaced the invalidate's session or the session had ended before, which may have applied.
    Failed = 6,
    /// A get the owner refused under pressure.
    Pressure = 7,
    /// A put that may be published; the driver never sends it again.
    Unknown = 8,
    /// An operation the driver ended with no send call that reported a frame of it taken: at each endpoint of its slot that the router offered it to, the engine held no session or no route for it or, for an invalidate, its client had spent its request numbers; every endpoint of its slot holds the slot's fault; or its key names no slot. It is a refusal at admission and no reading that the owner is dark: an opening in flight or a backoff of the session policy is no refusal by itself, since the engine admits under an earlier session while one serves, and a request an earlier session admitted ends by its own ending. For an invalidate that says less than unsent where a transport reports no datagram taken for a post it may have placed: an INVALIDATE the driver offered before may have reached the owner of the endpoint it waited at, also where the walk then passed that endpoint and a later endpoint of the slot took the invalidate, and a repeat under a new request field may evict again.
    OwnerUnavailable = 9,
    /// An operation its deadline ended ahead of any terminal, but for a put that the engine never admitted where the driver's turn ends it, or that still waited in its entry of a hosted handle's completion table, which reads `NotStarted`; a put or an invalidate may have applied. An invalidate whose session ended with no later session active by its deadline ends so.
    Expired = 10,
    /// A get or an invalidate the caller cancelled; an invalidate that was sent may have applied.
    Cancelled = 11,
    /// A request that had no terminal when its runtime stopped; a put the engine admitted, or whose admission is not known, may be published, and an invalidate may have applied. The completion table of a hosted handle writes it in [`Table::stop`](super::table::Table::stop), which its caller calls behind a proven stop alone, and the driver writes it for no operation.
    Stopped = 12,
    /// A request that had no terminal when its runtime was contained, a put that still waited in its entry among them; a put the engine admitted, or whose admission is not known, may be published, and an invalidate may have applied. The completion table of a hosted handle writes it in [`Table::contain`](super::table::Table::contain), and the driver writes it for no operation.
    Contained = 13,
}

const PIECE: u64 = 8;

/// What an operation asks of the owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    /// The key's object, within the driver's caps.
    Get,
    /// The first `metadata_len + body_len` bytes of the buffer, metadata then body, at cache `version` for `ttl_ms` milliseconds.
    Put {
        version: CacheVersion,
        metadata_len: u32,
        body_len: u32,
        ttl_ms: u32,
    },
    /// The removal of the key's object, and the end of its fill in flight, each unless its version is nonzero, above `high` and still admitted by the owner's coverage with this interval in it. The owner leaves an object or a fill at a nonzero version above `high` that its coverage still admits, and while its coverage holds the entry it refuses a fill of the key at a version inside the interval and one at version 0, which it judges by the key alone.
    Invalidate { low: u64, high: u64 },
}

/// One submit: the request, its instants as the caller read them, its deadline, and the buffer the operation owns until its terminal returns it. The driver carries both instants to the terminal unread and orders its own two, `admitted_us` at or before `decided_us`. A caller whose turns run at or after `attempted_us` reads `attempted_us`, `admitted_us` and `decided_us` in order; `intended_us` is the caller's alone and stands in no order the driver keeps. Its `Debug` prints the buffer's length and no byte of it.
pub struct Submit {
    pub key: [u8; 32],
    pub request: Request,
    /// When the caller intended the request to arrive.
    pub intended_us: u64,
    /// When the caller's attempt began, which may stand before the `submit` call: a put whose buffer the caller reserved first carries that reservation's time.
    pub attempted_us: u64,
    /// The first turn at or after this time ends the operation if nothing ended it before: `NotStarted` where it is a put the engine never admitted, `Expired` otherwise.
    pub deadline_us: u64,
    /// A put's bytes, a get's room of at least both caps, and nothing an invalidate reads.
    pub buffer: Box<[u8]>,
}

/// The request and its instants, with the buffer as its length: a buffer is used again from request to request, and bytes an earlier one left may stand in it.
impl std::fmt::Debug for Submit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Submit")
            .field("key", &self.key)
            .field("request", &self.request)
            .field("intended_us", &self.intended_us)
            .field("attempted_us", &self.attempted_us)
            .field("deadline_us", &self.deadline_us)
            .field("room", &self.buffer.len())
            .finish()
    }
}

/// The caps every get asks with and every put's lengths stay within.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub metadata_cap: u32,
    pub body_cap: u32,
}

impl Limits {
    /// Whether `submit` is valid at `now_us`, the time of the caller's call: the whole of the driver's own [`Refusal::Invalid`], on passed-in time, so a caller on another thread judges a request as the driver does.
    ///
    /// A submit is invalid for a deadline not after `now_us`; a put with a length above its cap or a zero time to live; an invalidate whose `low` exceeds its `high`; and a buffer shorter than the bytes the request names, both caps for a get and both lengths for a put.
    #[must_use = "an unread check refuses nothing"]
    pub fn admits(&self, submit: &Submit, now_us: u64) -> bool {
        self.takes(
            submit.request,
            submit.buffer.len(),
            submit.deadline_us,
            now_us,
        )
    }

    /// [`admits`](Self::admits) for a request whose buffer of `room` bytes stands apart from it, as a lent buffer that went back to its entry does.
    pub(super) fn takes(
        &self,
        request: Request,
        room: usize,
        deadline_us: u64,
        now_us: u64,
    ) -> bool {
        let room = room as u64;
        let shaped = match request {
            Request::Get => room >= u64::from(self.metadata_cap) + u64::from(self.body_cap),
            Request::Put {
                metadata_len,
                body_len,
                ttl_ms,
                ..
            } => {
                metadata_len <= self.metadata_cap
                    && body_len <= self.body_cap
                    && ttl_ms != 0
                    && room >= u64::from(metadata_len) + u64::from(body_len)
            }
            Request::Invalidate { low, high } => low <= high,
        };
        shaped && deadline_us > now_us
    }
}

/// Why a submit was refused, and the cause of a refused rekey, which reads `Busy` by its own rule, for a live request or for another rekey's place, as `Rekeyed` states. Each number is part of the interface, as an [`Outcome`]'s is; 3 is the stop's and 4 the containment's, which a caller around the driver answers and the driver's own submit never does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Refusal {
    /// The table holds no free entry.
    Busy = 1,
    /// [`Limits::admits`] refused the submit, or a caller around the driver refused it by a rule of its own: the completion table of a hosted handle, which takes a put through a lent buffer alone, refuses so a put offered to its [`submit`](super::table::Table::submit).
    Invalid = 2,
    /// Admission is closed: the runtime's stop began. The completion table of a hosted handle refuses so from its close on, while a request the polling side holds may still end as the engine decides it, and the driver's own submit never does.
    Stopped = 3,
    /// The runtime is contained. The completion table of a hosted handle refuses so from its containment on, in the stop's place where a stop began ahead of it, and the driver's own submit never does.
    Contained = 4,
}

/// A refused submit. Nothing changed, and the submit returns whole.
#[derive(Debug)]
pub struct Refused {
    pub cause: Refusal,
    pub submit: Submit,
}

/// A handle to one submitted operation: its entry and the count of the operations that entry held before, so a handle never names a later operation of its entry. An entry whose count reached its last value retires with its operation, so no count is used twice. A handle is valid with the driver that issued it alone: another driver reads it as a handle of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use = "an operation's terminal, and with it its buffer and its entry, is reached through its handle alone"]
pub struct OperationId {
    pub(super) entry: u32,
    pub(super) generation: u64,
}

/// A `Complete` get's object, as the engine's manifest gave it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Object {
    pub metadata_len: u32,
    pub body_len: u32,
    /// The manifest's allocation, never zero where present: a get whose fragments came under a manifest that names allocation zero ends `Failed`. The engine hands a manifest out with a fragment lease alone, and an object with no byte has no fragment, so `None` says the driver did not observe the allocation, never that the owner allocated nothing.
    pub allocation: Option<u64>,
}

/// An operation's one terminal. Its `Debug` prints the buffer's length and no byte of it.
#[derive(PartialEq, Eq)]
pub struct Terminal {
    pub outcome: Outcome,
    /// The status the engine's outcome carries: of a `Pressure` or `Failed` get as the engine decided it, or the integrity status of a get the driver failed for a fragment's manifest that names allocation zero, and of a `Failed` put as the owner gave it. `None` says the driver observed no status, never that the owner gave none: a `Missing` get carries none whichever status the owner's reply gave, and an `Unknown` put none also where the owner's own PUT ERROR said it could not tell.
    pub status: Option<Status>,
    /// The index of the endpoint whose reply decided the operation, where the engine's outcome names one. `None` says the driver observed no deciding reply, never that the owner sent none: it stands where the deadline, a cancel, a stop, a containment, an admission refusal, the activating READY of a later session, which ends a sent invalidate `Failed`, or the engine itself decided the operation, by its own wait, a session's end, a route that stopped admitting the session or its refusal of an object above the get's caps, and for an `Unknown` put also where the owner's own PUT ERROR said it could not tell.
    pub endpoint: Option<u32>,
    /// The object of a `Complete` get; `None` under every other outcome in a terminal the driver writes or the completion table builds.
    pub object: Option<Object>,
    /// The operation's buffer. Only [`bytes`](Self::bytes) of it means anything: a put's bytes or an earlier request's bytes may stand in the rest, and a get that named no object left zeros where it had copied fragments.
    buffer: Box<[u8]>,
    pub intended_us: u64,
    pub attempted_us: u64,
    /// The time of the turn whose engine call admitted the operation, for an invalidate the turn in which the transport took its INVALIDATE; `None` for one the engine never admitted. In a terminal the completion table of a hosted handle builds itself, at a deadline, a stop or a containment, `None` says that the admission is not known, never that there was none.
    pub admitted_us: Option<u64>,
    /// The time of the turn that wrote this terminal; in one the completion table builds itself, the clock read its take, its turn, its stop or its containment passed.
    pub decided_us: u64,
}

/// Every field but the buffer, which stands as its length: only [`Terminal::bytes`] of it is this operation's, and bytes an earlier request left may stand in the rest.
impl std::fmt::Debug for Terminal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Terminal")
            .field("outcome", &self.outcome)
            .field("status", &self.status)
            .field("endpoint", &self.endpoint)
            .field("object", &self.object)
            .field("room", &self.buffer.len())
            .field("intended_us", &self.intended_us)
            .field("attempted_us", &self.attempted_us)
            .field("admitted_us", &self.admitted_us)
            .field("decided_us", &self.decided_us)
            .finish()
    }
}

impl Terminal {
    /// A terminal that carries no result of the engine and no buffer: `outcome`, decided at `decided_us`, with no status, endpoint or object.
    pub(super) fn without_result(
        outcome: Outcome,
        intended_us: u64,
        attempted_us: u64,
        admitted_us: Option<u64>,
        decided_us: u64,
    ) -> Self {
        Self {
            outcome,
            status: None,
            endpoint: None,
            object: None,
            buffer: Box::default(),
            intended_us,
            attempted_us,
            admitted_us,
            decided_us,
        }
    }

    /// The terminal a polling side that ran no engine publishes for `submit`: `outcome`, decided at `decided_us` by no endpoint, with the request's own buffer and instants and no admission.
    #[cfg(any(test, kani))]
    pub(crate) fn of(submit: Submit, outcome: Outcome, decided_us: u64) -> Self {
        Self {
            buffer: submit.buffer,
            ..Self::without_result(
                outcome,
                submit.intended_us,
                submit.attempted_us,
                None,
                decided_us,
            )
        }
    }

    /// A `Complete` get's bytes, metadata then body; empty under every other outcome, whatever object the terminal names, and for an object whose lengths a caller set past the buffer.
    pub fn bytes(&self) -> &[u8] {
        let object = (self.object).filter(|_| self.outcome == Outcome::Complete);
        let len = object.map_or(0, |object| {
            object.metadata_len as usize + object.body_len as usize
        });
        self.buffer.get(..len).unwrap_or(&[])
    }

    /// The operation's buffer, for its next request. Only [`bytes`](Self::bytes) of it meant anything: a put's bytes or an earlier request's bytes may stand in the rest, and a get that named no object left zeros where it had copied fragments.
    pub fn into_buffer(self) -> Box<[u8]> {
        self.buffer
    }

    /// Whether the terminal's buffer is the one `place` names by its address and its length. A buffer moves from holder to holder and is never copied, so while it lives the address it had when its operation began names it among the buffers that hold a byte; buffers that hold none share one address.
    pub(super) fn stands_at(&self, place: (usize, usize)) -> bool {
        place_of(&self.buffer) == place
    }
}

/// The place of `buffer`, its address and its length, by which the completion table holds a buffer that comes back to the one that left.
pub(super) fn place_of(buffer: &[u8]) -> (usize, usize) {
    (buffer.as_ptr().addr(), buffer.len())
}

/// What a take of an operation's terminal found.
#[derive(Debug, PartialEq, Eq)]
#[must_use = "a taken terminal is the one holder of its operation's buffer"]
pub enum Taken {
    /// The operation has no terminal yet.
    Pending,
    /// The operation's one terminal, which this take removed.
    Done(Terminal),
    /// The handle names no operation: its terminal was taken, or its entry holds a later operation.
    Gone,
}

/// What the engine holds for an operation.
#[derive(Debug, Clone, Copy)]
enum Engine {
    /// Nothing: the engine has not admitted the operation, or its request retired.
    Idle,
    /// A GET, with the manifest of the fragments copied so far.
    Get {
        id: RequestId,
        manifest: Option<Manifest>,
        filled: usize,
    },
    /// `supplied` counts the upload's leading fragments copied into source slots. `starved` records whether the last step had to wait for a source slot for the next fragment. `copying` requests an immediate turn when the last step copied `PIECE` fragments and more remain.
    Put {
        id: RequestId,
        supplied: u32,
        starved: bool,
        copying: bool,
    },
    /// A sent INVALIDATE: the request field the engine's call returned, the identity of the offer the transport took, and the epoch of the session that sent it. The request field never repeats within the engine's `u64` count of invalidate calls, retries included.
    Invalidate { request: u64, epoch: u64 },
}

/// One turn as an operation's step reads it, and as the admission of a request keeps it for the session policy.
#[derive(Debug, Clone, Copy)]
pub(super) struct Turn {
    pub(super) now_us: u64,
    /// The session generation the turn stands under, after its poll.
    pub(super) generation: u64,
    /// The datagrams the client had accepted by the end of the turn's poll: the driver's count of the peer's datagrams.
    pub(super) accepted: u64,
}

/// How a pending operation ends: the terminal's outcome, status and object, and whether a reply of the owner decided it.
struct Ending {
    outcome: Outcome,
    status: Option<Status>,
    replied: bool,
    object: Option<Object>,
}

impl Ending {
    /// An ending no reply of the owner decided.
    fn local(outcome: Outcome) -> Self {
        Self {
            outcome,
            status: None,
            replied: false,
            object: None,
        }
    }

    /// An ending a reply of the owner decided.
    fn replied(outcome: Outcome) -> Self {
        Self {
            replied: true,
            ..Self::local(outcome)
        }
    }
}

/// Whether the transport took the first GET frame of get `id`, whose outcome is decided: the request's own bit, which no other request's history moves.
fn first_taken<'m, D: Datagrams<'m>>(client: &Client<'m, D>, id: RequestId) -> bool {
    #[cfg(test)]
    if planted(Plant::LifetimeCounts) {
        let report = client.fetch_report();
        return report.outcomes.total() == report.first_sends.iter().sum::<u64>();
    }
    client.first_taken(id) == Some(true)
}

/// One operation in the driver's table.
pub(super) struct Operation {
    key: [u8; 32],
    request: Request,
    /// The slot the key function gave the key.
    slot: u32,
    /// The place in the slot's endpoint list the operation stands at: the endpoint it is offered to next or, once admitted, the one whose client holds its engine request. It rises, so no endpoint is offered the operation behind a later one, but for THE WAITING REQUEST'S REVISIT of the router's module, which stands a waiting get or put at an earlier endpoint that took its slot; an admitted operation's place stands.
    place: u32,
    /// The endpoint at `place`, whose client every engine call of the operation goes to; endpoint 0 until a turn first stands the operation at an endpoint of its slot, whether that turn offers it there or a stop holds it back, so the endpoint says nothing of an offer made. An endpoint under its slot's fault is passed over and the operation is not stood there.
    endpoint: u32,
    deadline_us: u64,
    intended_us: u64,
    attempted_us: u64,
    admission: Option<Turn>,
    cancelled: bool,
    /// The causes an engine has turned this operation down for, one bit a cause: a get's by its [`GetRefused`], a put's and an invalidate's by its [`PutRefused`], each at an admission offer, and for a put [`WAITED`] beside them, its first wait for a source slot. An operation is of one kind for its life, so the three kinds share the byte. A new operation starts with none, whatever its entry held and whatever its key was refused for before.
    refused: u8,
    engine: Engine,
    /// Held until the terminal is written, which takes it.
    buffer: Option<Box<[u8]>>,
    terminal: Option<Terminal>,
}

impl Operation {
    pub(super) fn new(submit: Submit, slot: u32) -> Self {
        Self {
            key: submit.key,
            request: submit.request,
            slot,
            place: 0,
            endpoint: 0,
            deadline_us: submit.deadline_us,
            intended_us: submit.intended_us,
            attempted_us: submit.attempted_us,
            admission: None,
            cancelled: false,
            refused: 0,
            engine: Engine::Idle,
            buffer: Some(submit.buffer),
            terminal: None,
        }
    }

    /// Whether no terminal is written yet.
    pub(super) fn pending(&self) -> bool {
        self.buffer.is_some()
    }

    /// Whether the operation's terminal stands, written and taken by no call, for a case's premise.
    #[cfg(test)]
    pub(super) fn ended(&self) -> bool {
        self.terminal.is_some()
    }

    /// Whether the operation still waits for the engine to admit it.
    pub(super) fn waiting(&self) -> bool {
        self.pending() && self.admission.is_none()
    }

    /// The operation's slot and the place in the slot's endpoint list it stands at.
    pub(super) fn stands(&self) -> (u32, u32) {
        (self.slot, self.place)
    }

    /// The endpoint whose client the operation's engine calls go to.
    pub(super) fn endpoint(&self) -> usize {
        self.endpoint as usize
    }

    #[inline]
    pub(super) fn get(&self) -> Option<RequestId> {
        match self.engine {
            Engine::Get { id, .. } => Some(id),
            Engine::Idle | Engine::Put { .. } | Engine::Invalidate { .. } => None,
        }
    }

    #[inline]
    pub(super) fn destination(
        &mut self,
        endpoint: usize,
        request: RequestId,
        offset: u64,
        len: usize,
    ) -> Option<&mut [u8]> {
        if self.endpoint as usize != endpoint {
            return None;
        }
        let Engine::Get { id, filled, .. } = &mut self.engine else {
            return None;
        };
        if *id != request {
            return None;
        }
        let from = usize::try_from(offset).ok()?;
        let to = from.checked_add(len)?;
        let range = self.buffer.as_deref_mut()?.get_mut(from..to)?;
        *filled = (*filled).max(to);
        Some(range)
    }

    /// Whether the operation may revisit an earlier endpoint of its slot while it waits: a get or a put, of which nothing left for an engine that never admitted it. An invalidate never does: where a transport reports no datagram taken for a post it may have placed, an INVALIDATE that waited for the engine's room at one endpoint may have reached that endpoint's owner, so it only walks on.
    pub(super) fn revisits(&self) -> bool {
        !matches!(self.request, Request::Invalidate { .. })
    }

    /// Stands a waiting operation at `place` of its slot's list, which holds `endpoint`: a later place, or an earlier one for an operation that [`revisits`](Self::revisits).
    pub(super) fn stand_at(&mut self, place: u32, endpoint: usize) {
        debug_assert!(self.waiting() && (place >= self.place || self.revisits()));
        (self.place, self.endpoint) = (place, endpoint as u32);
    }

    /// The rooms of an engine client the operation's offer asks for: receive boxes and a request slot for a get, a request slot for a put, and neither for an invalidate. A stop for one of them holds the operation's offer back.
    pub(super) fn rooms(&self) -> &'static [Room] {
        match self.request {
            Request::Get => &[Room::Receive, Room::Request],
            Request::Put { .. } => &[Room::Request, Room::Upload],
            Request::Invalidate { .. } => &[],
        }
    }

    /// Ends a waiting operation `OwnerUnavailable` at `now_us`: no endpoint of its slot is left to offer it to, or its key names no slot. No send call reported a frame of it taken.
    pub(super) fn unavailable(&mut self, now_us: u64) {
        debug_assert!(self.waiting());
        self.end(Ending::local(Outcome::OwnerUnavailable), now_us);
    }

    /// A negative control's planted defect: a pending get or put whose engine request its session ended, or whose upload the engine ended `Unknown`, goes back to waiting at the next place of its slot, so the turn's offers send it again. Returns whether it did.
    #[cfg(test)]
    pub(super) fn strand<'m, D: Datagrams<'m>>(&mut self, client: &Client<'m, D>) -> bool {
        let ended = match self.engine {
            Engine::Get { id, .. } => {
                (client.terminal(id)).is_some_and(|decided| decided.decided_by == Decider::Session)
            }
            Engine::Put { id, .. } => client.put_outcome(id) == Some(UploadOutcome::Unknown),
            Engine::Idle | Engine::Invalidate { .. } => false,
        };
        let moved = self.pending() && ended && planted(Plant::OfferedAgain);
        if moved {
            (self.engine, self.admission, self.place) = (Engine::Idle, None, self.place + 1);
        }
        moved
    }

    /// The time of the turn whose engine call admitted the operation, once one did: the instant of the saved admission, as the terminal carries it.
    pub(super) fn admitted_us(&self) -> Option<u64> {
        self.admission.map(|admitted| admitted.now_us)
    }

    /// Whether the entry's record may be removed: the terminal was taken and the engine's request retired.
    pub(super) fn released(&self) -> bool {
        !self.pending() && self.terminal.is_none() && matches!(self.engine, Engine::Idle)
    }

    /// The earliest time a turn has work for the operation that no arriving datagram brings, read at the end of the turn at `now_us`: the deadline while the operation is pending, and `now_us` itself while its ended engine request waits to retire. An invalidate no engine call has sent asks for no turn of its own here: the turn that offered it and found it unsent asks for one, one that a turn held back behind a refused send of its endpoint is offered in the turn the refused one's offer named or in an earlier one, and one that waits behind a pending invalidate of its key and interval is offered in the turn that ends that one or that finds the slot's route moved from that one's endpoint.
    pub(super) fn wake_us(&self, now_us: u64) -> Option<u64> {
        if !self.pending() {
            return (!matches!(self.engine, Engine::Idle)).then_some(now_us);
        }
        if matches!(self.engine, Engine::Put { copying: true, .. }) {
            return Some(now_us);
        }
        Some(self.deadline_us)
    }

    /// Whether the operation is an invalidate whose INVALIDATE no engine call has sent.
    pub(super) fn unsent(&self) -> bool {
        self.waiting() && matches!(self.request, Request::Invalidate { .. })
    }

    /// The key and the interval of an invalidate, sent or not, by which the driver's index files it; `None` for a get or a put.
    pub(super) fn interval(&self) -> Option<(&[u8; 32], u64, u64)> {
        match self.request {
            Request::Invalidate { low, high } => Some((&self.key, low, high)),
            Request::Get | Request::Put { .. } => None,
        }
    }

    /// Whether this operation is a pending sent invalidate of the key and the interval of `other`, an invalidate no engine call has sent, which then waits unoffered until the slot's route has moved from this operation's endpoint to another endpoint of the slot. The owner holds one asker for a key and an interval under a session and answers the INVALIDATE of the highest sequence alone, so of two such invalidates out at once the earlier would never be acknowledged.
    pub(super) fn defers(&self, other: &Self) -> bool {
        self.invalidation().is_some() && self.key == other.key && self.request == other.request
    }

    /// Marks a pending operation cancelled, for its next turn to act on, and returns whether this call did.
    pub(super) fn cancel(&mut self) -> bool {
        let marked = self.pending() && !self.cancelled;
        self.cancelled |= marked;
        marked
    }

    pub(super) fn take(&mut self) -> Taken {
        match self.terminal.take() {
            Some(terminal) => Taken::Done(terminal),
            None if self.pending() => Taken::Pending,
            None => Taken::Gone,
        }
    }

    /// The request field of the INVALIDATE a pending invalidate sent.
    pub(super) fn invalidation(&self) -> Option<u64> {
        match self.engine {
            Engine::Invalidate { request, .. } if self.pending() => Some(request),
            _ => None,
        }
    }

    /// Whether the operation's last step left a pending put's next fragment waiting for a source slot: the engine refused its supply for `Slots` or for `Prefix`, which the return of a source slot ends, and a slot the device returns brings no datagram.
    pub(super) fn starved(&self) -> bool {
        self.pending() && matches!(self.engine, Engine::Put { starved: true, .. })
    }

    #[cold]
    pub(super) fn supply_ahead<'m, D: Datagrams<'m>>(&mut self, client: &mut Client<'m, D>) {
        if self.starved() && !self.cancelled {
            let _ = self.progress(client);
        }
    }

    /// THE WAIT IS COUNTED FROM THE PUT'S OWN MARK: where this put's last supply left it waiting for a source slot, as [`starved`](Self::starved) reads, and no earlier supply of it did, adds one to the waits of `counted` and marks the put with [`WAITED`]; a put that holds the mark, and one that does not wait, add nothing. The driver calls it behind each call that can make a put's first such supply, the turn's step and the admission's offer, and ahead of the next call that moves the put: a later step clears the wait that a step leaves, so a count taken behind the turn's step alone would miss a put that its admission found no slot for and the next step supplied. A put that [`supply_ahead`](Self::supply_ahead) moves waited before that call, so it holds the mark. A fragment the engine refuses as not ready, `NotReady`, leaves no wait and adds nothing.
    pub(super) fn count_wait(&mut self, counted: &mut TurnedDown) {
        if self.starved() {
            count_once(
                &mut counted.source_waits,
                &mut counted.changed,
                &mut self.refused,
                WAITED,
            );
        }
    }

    /// Whether `invalidated` acknowledges this pending invalidate: it names the request field the engine's call returned, with the key and the interval that call sent, and its record carries the epoch of the session that sent the INVALIDATE.
    pub(super) fn acknowledged_by(&self, invalidated: &Invalidated) -> bool {
        let Request::Invalidate { low, high } = self.request else {
            return false;
        };
        let Engine::Invalidate { request, epoch } = self.engine else {
            return false;
        };
        self.pending()
            && (request, epoch) == (invalidated.request, invalidated.epoch)
            && (self.key, low, high) == (invalidated.key, invalidated.low, invalidated.high)
    }

    /// The admission, where it happened under session generation `generation` and that is not the count's last value, at which sessions no longer differ by it.
    fn admitted_under(&self, generation: u64) -> Option<Turn> {
        (self.admission).filter(|sent| sent.generation == generation && generation != u64::MAX)
    }

    /// `unheard` returns the admission time of a pending get, put, or sent invalidate if `turn.generation` matches its admission generation and the driver's accepted peer-datagram count is unchanged since admission.
    pub(super) fn unheard(&self, turn: Turn) -> Option<u64> {
        let held = !matches!(self.engine, Engine::Idle);
        let admission = self.admitted_under(turn.generation)?;
        (self.pending() && held && admission.accepted == turn.accepted).then_some(admission.now_us)
    }

    pub(super) fn rests(&self, unheard: Option<u64>) -> Option<u64> {
        let rests = unheard.is_none() && self.pending() && self.get().is_some();
        rests.then_some(self.deadline_us)
    }

    pub(super) fn put_rests(&self, unheard: Option<u64>) -> Option<(RequestId, u64)> {
        let Engine::Put {
            id,
            starved: false,
            copying: false,
            ..
        } = self.engine
        else {
            return None;
        };
        let rests = unheard.is_none() && self.pending() && !self.cancelled;
        rests.then_some((id, self.deadline_us))
    }

    #[cfg(test)]
    pub(super) fn put(&self) -> Option<(RequestId, u32)> {
        match self.engine {
            Engine::Put { id, supplied, .. } => Some((id, supplied)),
            _ => None,
        }
    }

    /// Ends a pending invalidate `Acknowledged` at `now_us`.
    pub(super) fn acknowledge(&mut self, now_us: u64) {
        self.end(Ending::replied(Outcome::Acknowledged), now_us);
    }

    /// Writes the terminal at `now_us` and gives it the buffer, with the fragments of a get that names no object cleared; an operation whose terminal is written keeps it.
    fn end(&mut self, ending: Ending, now_us: u64) {
        let Some(mut buffer) = self.buffer.take() else {
            return;
        };
        // A get that names no object hands back none of the object's bytes: the fragments it copied are cleared.
        if let Engine::Get {
            manifest, filled, ..
        } = self.engine
            && ending.object.is_none()
        {
            let named = manifest.map_or(0, |manifest| {
                manifest.metadata_len as usize + manifest.body_len as usize
            });
            #[cfg(test)]
            let filled = if planted(Plant::LentKept) { 0 } else { filled };
            let copied = named.max(filled).min(buffer.len());
            buffer[..copied].fill(0);
        }
        // A sent INVALIDATE leaves nothing in the engine to retire.
        if matches!(self.engine, Engine::Invalidate { .. }) {
            self.engine = Engine::Idle;
        }
        self.terminal = Some(Terminal {
            outcome: ending.outcome,
            status: ending.status,
            endpoint: ending.replied.then_some(self.endpoint),
            object: ending.object,
            buffer,
            intended_us: self.intended_us,
            attempted_us: self.attempted_us,
            admitted_us: self.admission.map(|admitted| admitted.now_us),
            decided_us: now_us,
        });
    }

    /// One turn's step, after the client's poll. At or after its deadline a pending operation ends: `NotStarted` where it is a put the engine never admitted, and `Expired` otherwise, a put the engine admitted also where no frame of it was yet offered to a send call, since a due operation takes no ending from the engine. Else a cancelled one ends, a put the engine holds through the engine's own cancel; else the engine's request moves forward and its outcome ends it. An ended operation shows the session policy how its engine request ended and retires that request. Returns whether the deadline or the cancel dropped a result the owner had decided, and what the policy is shown.
    pub(super) fn advance<'m, D: Datagrams<'m>>(
        &mut self,
        client: &mut Client<'m, D>,
        turn: Turn,
        gets: &mut Gets,
    ) -> (bool, Option<Signal>) {
        let now_us = turn.now_us;
        let mut dropped = false;
        if self.pending() {
            let due = now_us >= self.deadline_us;
            #[cfg(test)]
            let due = due && !planted(Plant::NoDeadline);
            let settles = matches!(self.engine, Engine::Put { .. });
            #[cfg(test)]
            let settles = settles && !planted(Plant::CancelledPutNotStarted);
            let ending = if due {
                dropped = self.stop(client);
                // A put's admission is written where the engine's `put` call returned a request, and that call makes no send call: a put with no admission has no upload in the engine, so no send call was offered a frame of it.
                let outcome =
                    match self.admission.is_none() && matches!(self.request, Request::Put { .. }) {
                        true => Outcome::NotStarted,
                        false => Outcome::Expired,
                    };
                Some(Ending::local(outcome))
            } else if !self.cancelled {
                self.progress(client)
            } else if settles {
                // The engine sends the put's cancel and settles it on the owner's reply, or `Unknown`, or `NotStarted` at once where no frame of it was handed to a send call.
                self.stop(client);
                self.progress(client)
            } else if matches!(self.request, Request::Put { .. }) {
                Some(Ending::local(Outcome::NotStarted))
            } else {
                dropped = self.stop(client);
                Some(Ending::local(Outcome::Cancelled))
            };
            if let Some(ending) = ending {
                self.end(ending, now_us);
            }
        }
        if self.pending() {
            return (dropped, None);
        }
        // The engine's ending is read behind the terminal too, which the deadline may have written first.
        let shown = self.shown(client, turn);
        self.retire(client, gets);
        (dropped, shown)
    }

    /// What the engine request of an ended operation shows the session policy at `turn`, read in every turn until the request retires. A request admitted under an earlier generation than the turn's shows nothing, and neither does one admitted at the generation's last value, where an earlier session's request reads as the standing one's. A get its session ended shows `Lost`. A put ended `Unknown`, so a send call was offered a frame of it, and a get ended by the engine's wait with its first GET frame taken, show `Silent` while the driver's count of the datagrams the client accepted still reads what it read at the admission: a datagram the client dropped since then does not count, and a copy of the standing session's READY or an ownership frame of a kind other than HOLDER that the shard routes take does. Under the same count, a get the caller's cancel ended, with its first GET frame taken in a poll ahead of the cancel's turn, shows `GivenUp` with its admission's time and the engine's time of the cancel, which each later reading repeats; the policy weighs that age against its floor.
    fn shown<'m, D: Datagrams<'m>>(&self, client: &Client<'m, D>, turn: Turn) -> Option<Signal> {
        let admission = self.admitted_under(turn.generation)?;
        let silent = Signal::Silent {
            admitted_us: admission.now_us,
        };
        let shown = match self.engine {
            Engine::Get { id, .. } => {
                let decided = client.terminal(id)?;
                let ended = match decided.decided_by {
                    Decider::Session => return Some(Signal::Lost),
                    Decider::Wait => silent,
                    #[cfg(test)]
                    Decider::Cancel if planted(Plant::CancelAsWait) => silent,
                    Decider::Cancel => {
                        // `GivenUp` requires the poll that first took a GET frame for `id` to have a timestamp strictly earlier than `decided.decided_us`.
                        let taken_us = client.first_taken_us(id)?;
                        if taken_us >= decided.decided_us {
                            return None;
                        }
                        Signal::GivenUp {
                            admitted_us: admission.now_us,
                            ended_us: decided.decided_us,
                        }
                    }
                    Decider::Owner => return None,
                };
                first_taken(client, id).then_some(ended)
            }
            Engine::Put { id, .. } => {
                (client.put_outcome(id) == Some(UploadOutcome::Unknown)).then_some(silent)
            }
            Engine::Idle | Engine::Invalidate { .. } => None,
        };
        #[cfg(test)]
        if planted(Plant::SilenceOff)
            || (planted(Plant::SilenceOfGetsAlone) && matches!(self.engine, Engine::Put { .. }))
        {
            return None;
        }
        shown.filter(|_| admission.accepted == turn.accepted)
    }

    /// Cancels the engine's request, and returns whether the engine already held a result of it that a reply of the owner decided: a get the owner decided, and a put the owner settled `Published` or `Failed`. An owner's reply that it could not tell a put's outcome settles nothing, reads as `Unknown` like no reply, and is not counted.
    fn stop<'m, D: Datagrams<'m>>(&self, client: &mut Client<'m, D>) -> bool {
        let (id, replied) = match self.engine {
            Engine::Get { id, .. } => {
                let decided = client.terminal(id);
                (
                    id,
                    decided.is_some_and(|terminal| terminal.decided_by == Decider::Owner),
                )
            }
            Engine::Put { id, .. } => (
                id,
                matches!(
                    client.put_outcome(id),
                    Some(UploadOutcome::Published | UploadOutcome::Failed(_))
                ),
            ),
            Engine::Idle | Engine::Invalidate { .. } => return false,
        };
        client.cancel(id);
        replied
    }

    /// Moves the engine's request forward and returns the ending its outcome gives, once it has one. A put declares its lengths once the owner's authority arrived and then copies its fragments, in order, into the source slots the engine has free; a sent invalidate has nothing to move. A put whose supply here finds no source slot is left waiting, which [`starved`](Self::starved) reads until the next call here, and the driver counts its first wait through [`count_wait`](Self::count_wait).
    fn progress<'m, D: Datagrams<'m>>(&mut self, client: &mut Client<'m, D>) -> Option<Ending> {
        let buffer = self.buffer.as_deref_mut()?;
        #[cfg(test)]
        let endpoint = self.endpoint;
        match &mut self.engine {
            Engine::Idle => None,
            Engine::Get { id, manifest, .. } => {
                // Each lease drops before the next is taken and before the caller reads the engine's deadline, which returns its box and raises the request's grant.
                while let Some(lease) = client.take(*id) {
                    *manifest = Some(lease.manifest());
                    #[cfg(test)]
                    super::note_exposed(buffer, endpoint, lease.bytes());
                    #[cfg(test)]
                    if planted(Plant::ZeroAllocation)
                        && let Some(manifest) = manifest
                    {
                        manifest.allocation = 0;
                    }
                    #[cfg(test)]
                    if planted(Plant::LastFragmentDropped)
                        && lease.index() + 1 == lease.manifest().count()
                    {
                        let at = lease.offset() as usize;
                        buffer[at..at + lease.bytes().len()].fill(0);
                        continue;
                    }
                    assert!(
                        lease.copied(),
                        "a fragment of a pending get is in its buffer"
                    );
                }
                let decided = client.terminal(*id)?;
                let (outcome, status) = match decided.outcome {
                    // No completion names allocation zero. The wire admits a manifest that names it on START, DATA and COMPLETE, so the driver is the first to judge it, where a fragment's lease gave the manifest: the get fails with no byte, under the endpoint whose frames carried the manifest, and the fragments it copied are cleared where it ends.
                    fetch::Outcome::Complete
                        if manifest.is_some_and(|manifest| manifest.allocation == 0) =>
                    {
                        (Outcome::Failed, Some(Status::IntegrityError))
                    }
                    fetch::Outcome::Complete => (Outcome::Complete, None),
                    fetch::Outcome::Missing => (Outcome::Missing, None),
                    fetch::Outcome::Pressure(status) => (Outcome::Pressure, Some(status)),
                    fetch::Outcome::Failed(status) | fetch::Outcome::Incomplete(status) => {
                        (Outcome::Failed, Some(status))
                    }
                };
                // A complete object with no byte has no fragment, so no lease gave its manifest.
                let object = (outcome == Outcome::Complete).then(|| Object {
                    metadata_len: manifest.map_or(0, |manifest| manifest.metadata_len),
                    body_len: manifest.map_or(0, |manifest| manifest.body_len),
                    allocation: manifest.map(|manifest| manifest.allocation),
                });
                Some(Ending {
                    outcome,
                    status,
                    replied: decided.decided_by == Decider::Owner,
                    object,
                })
            }
            Engine::Put {
                id,
                supplied,
                starved,
                copying,
            } => {
                // The wait is the step's own: one an earlier step found says nothing of this one.
                (*starved, *copying) = (false, false);
                if let Some(outcome) = client.put_outcome(*id) {
                    return Some(match outcome {
                        UploadOutcome::Published => Ending::replied(Outcome::Published),
                        UploadOutcome::Failed(status) => Ending {
                            status: Some(status),
                            ..Ending::replied(Outcome::Failed)
                        },
                        UploadOutcome::NotStarted => Ending::local(Outcome::NotStarted),
                        UploadOutcome::Unknown => Ending::local(Outcome::Unknown),
                    });
                }
                let Request::Put {
                    metadata_len,
                    body_len,
                    ttl_ms,
                    ..
                } = self.request
                else {
                    return None;
                };
                if (client.prepare(*id, metadata_len, body_len, ttl_ms)).is_err() {
                    return None;
                }
                let total = u64::from(metadata_len) + u64::from(body_len);
                let first = client.put_first(*id)?;
                let count = FragmentGeometry::cut_fragments(first, total);
                // One copy a fragment, into a source slot. The engine takes a copy into a free source slot behind the owner's READY, or ahead of it for a fragment sent ahead; the grant gates sending, not copying. The engine refuses a fragment while it holds no slot for it, and a later turn offers it again. THE REFUSAL'S KIND IS KEPT: where it is `Slots` or `Prefix`, the turn that made this step names the next one within the interval of this endpoint's client, since the device's return of a slot brings no datagram.
                let end = count.min(u64::from(*supplied) + PIECE);
                while u64::from(*supplied) < end {
                    let range = FragmentGeometry::cut_fragment(first, *supplied, total);
                    let bytes = &buffer[range.start as usize..range.end as usize];
                    if let Err(refused) = client.supply(*id, *supplied, bytes) {
                        #[cfg(test)]
                        super::note_refused(*supplied, refused);
                        *starved =
                            matches!(refused, SupplyRefused::Slots | SupplyRefused::Prefix(_));
                        break;
                    }
                    *supplied += 1;
                }
                *copying = u64::from(*supplied) == end && end < count;
                None
            }
            Engine::Invalidate { .. } => None,
        }
    }

    /// Ends a pending sent invalidate `Failed` at `now_us`. The driver calls it in each turn that took an activating READY, which by EVERY ACTIVATION IS SEEN of the driver's invariants is each turn in which it sees an activation, behind that turn's acknowledgments and ahead of its offers: every invalidate it meets was sent before that READY, under an earlier session, and the engine admits an INVALIDATED only under the session that stands at its frame, so one that reached the inbox ahead of the READY has acknowledged already.
    pub(super) fn outlive(&mut self, now_us: u64) {
        if self.invalidation().is_some() {
            self.end(Ending::local(Outcome::Failed), now_us);
        }
    }

    /// `withhold` ends a pending sent invalidate with `Outcome::Failed` at `turn.now_us`, even when `admitted_under(turn.generation)` returns `None`. A matching admission yields `Signal::Lost`.
    pub(super) fn withhold(&mut self, turn: Turn) -> Option<Signal> {
        self.invalidation()?;
        let admission = self.admitted_under(turn.generation);
        #[cfg(test)]
        if planted(Plant::RouteEndAcknowledged) {
            self.acknowledge(turn.now_us);
            return admission.map(|_| Signal::Lost);
        }
        self.end(Ending::local(Outcome::Failed), turn.now_us);
        #[cfg(test)]
        if planted(Plant::RouteEndSilent) {
            return admission.map(|sent| Signal::Silent {
                admitted_us: sent.now_us,
            });
        }
        admission.map(|_| Signal::Lost)
    }

    /// The `Plant::PurgeSentAgain` negative control resends an INVALIDATE while the original is pending.
    #[cfg(test)]
    pub(super) fn repeat<'m, D: Datagrams<'m>>(&mut self, client: &mut Client<'m, D>) {
        let Request::Invalidate { low, high } = self.request else {
            return;
        };
        if self.invalidation().is_none() || !planted(Plant::PurgeSentAgain) {
            return;
        }
        if let Ok(sent) = client.invalidate_under(self.key, low, high) {
            self.engine = Engine::Invalidate {
                request: sent.request,
                epoch: sent.epoch,
            };
        }
    }

    /// Retires the engine's request of an ended operation as soon as the engine lets it go: a GET once its CANCEL, if any, left, and an upload once `abandon` accepted an `Unknown` outcome and the device returned its source slots.
    fn retire<'m, D: Datagrams<'m>>(&mut self, client: &mut Client<'m, D>, gets: &mut Gets) {
        let retired = match self.engine {
            Engine::Idle | Engine::Invalidate { .. } => true,
            Engine::Get { id, .. } => {
                let retired = client.retire(id);
                // Successful retirement clears the get's entry in `gets` before `retire` returns.
                if retired {
                    gets.clear(self.endpoint as usize, id);
                }
                retired
            }
            Engine::Put { id, .. } => {
                // `abandon` accepts an `Unknown` upload and no other, so the driver never sends that put again.
                client.abandon(id);
                client.retire(id)
            }
        };
        if retired {
            self.engine = Engine::Idle;
        }
    }

    /// Ends a pending operation at `turn`'s time with an outcome the engine has decided for its get or its put, and asks the engine to retire that request, which the operation keeps until the engine lets it go, in this call or in a later turn's step; an operation the engine has not decided is left as it stands, with no fragment copied or supplied. The driver calls it behind the turn's step, where an offer of this turn may have ended the session inside the engine, so an outcome the engine decided there is written in the turn that produced it, ahead of a later turn's deadline or cancel. Returns what the engine request of an operation this call ended shows the session policy, read ahead of its retirement as the step reads it.
    pub(super) fn settle<'m, D: Datagrams<'m>>(
        &mut self,
        client: &mut Client<'m, D>,
        turn: Turn,
        gets: &mut Gets,
    ) -> Option<Signal> {
        let decided = match self.engine {
            Engine::Get { id, .. } => client.terminal(id).is_some(),
            Engine::Put { id, .. } => client.put_outcome(id).is_some(),
            Engine::Idle | Engine::Invalidate { .. } => false,
        };
        // The ending is shown to the policy ahead of the retirement, which takes the engine's request with it.
        let mut shown = None;
        if self.pending()
            && decided
            && let Some(ending) = self.progress(client)
        {
            self.end(ending, turn.now_us);
            shown = self.shown(client, turn);
            self.retire(client, gets);
        }
        shown
    }

    fn state_lengths<'m, D: Datagrams<'m>>(&mut self, client: &mut Client<'m, D>) {
        let (
            Engine::Put { id, .. },
            Request::Put {
                metadata_len,
                body_len,
                ttl_ms,
                ..
            },
        ) = (&self.engine, self.request)
        else {
            return;
        };
        let prepared = client.prepare(*id, metadata_len, body_len, ttl_ms);
        let total = u64::from(metadata_len) + u64::from(body_len);
        if prepared.is_ok() && FragmentGeometry::fragments(total) == 1 {
            let _ = self.progress(client);
        }
    }

    /// Offers a waiting operation to `client`, the engine client of the endpoint it stands at, at `turn`, with the engine's wait ending at the operation's deadline. An admitted operation keeps `turn` as its admission, and an invalidate the epoch of the session that sent its INVALIDATE beside its request field; the engine's pressure leaves it waiting at this endpoint, a get or a put with the room it was refused for and an invalidate as unsent; and a refusal for no session or no route, with no send call that reported a frame of it taken, leaves it waiting for the router to stand it at a later endpoint of its slot, at an earlier one that holds the slot's route where it [`revisits`](Self::revisits), or to end it, and carries what the session policy is shown. An invalidate whose client has spent its request numbers is refused alike, with nothing sent, and is left for the router to stand at a later endpoint or to end; that refusal carries nothing for the policy.
    ///
    /// AN OPERATION COUNTS ONCE A CAUSE: an operation the engine refuses adds one under its kind and the refusal's cause, a get to `gets` and a put or an invalidate to `counted`, where no engine refused this operation for that cause before, at this endpoint or at another, and nothing where one did. One operation can count under more than one cause, and an offer that is not made counts nothing. A crossed interval has no count: no operation of the table meets it. A put of one fragment that the engine admits and whose supply here finds no source slot adds its wait, as [`count_wait`](Self::count_wait) states.
    pub(super) fn offer<'m, D: Datagrams<'m>>(
        &mut self,
        client: &mut Client<'m, D>,
        limits: Limits,
        turn: Turn,
        gets: &mut AdmissionRefusals,
        counted: &mut TurnedDown,
    ) -> Offered {
        debug_assert!(self.waiting());
        let now_us = turn.now_us;
        // The turn's deadline step ran first, so the wait is above zero; the engine bounds what its frames carry of it.
        let wait_us = self.deadline_us.saturating_sub(now_us);
        // A put's or an invalidate's refusal: what the policy is shown where the owner is unavailable at this endpoint, else `waits`, the wait of its kind where the engine has no room yet. That arm holds `Interval` as well, which no operation of the table meets: `Limits::admits` refuses a submit whose `low` exceeds its `high`. Spent request numbers are neither, and show the policy nothing.
        let refused = |refused, waits| match refused {
            PutRefused::NoSession => Offered::Refused(Signal::Lost),
            PutRefused::Unrouted => Offered::Refused(Signal::Unrouted),
            PutRefused::RequestPressure | PutRefused::Interval => waits,
            // The engine builds the spent request numbers for an invalidate alone.
            PutRefused::RequestNumbersSpent => Offered::NumbersSpent,
        };
        let offered = match self.request {
            Request::Get => client
                .get_intended(
                    self.key,
                    limits.metadata_cap,
                    limits.body_cap,
                    self.intended_us,
                    now_us,
                    wait_us,
                )
                .map(|id| Engine::Get {
                    id,
                    manifest: None,
                    filled: 0,
                })
                .map_err(|refused| {
                    let (count, offered) = match refused {
                        GetRefused::NoSession => {
                            (&mut gets.no_session, Offered::Refused(Signal::Lost))
                        }
                        GetRefused::Unrouted => {
                            (&mut gets.unrouted, Offered::Refused(Signal::Unrouted))
                        }
                        GetRefused::ReceivePressure => {
                            (&mut gets.receive_pressure, Offered::Waits(Room::Receive))
                        }
                        GetRefused::RequestPressure => {
                            (&mut gets.request_pressure, Offered::Waits(Room::Request))
                        }
                    };
                    count_once(
                        count,
                        &mut counted.changed,
                        &mut self.refused,
                        1 << refused as u8,
                    );
                    offered
                }),
            Request::Put { version, .. } => client
                .put(self.key, version, now_us, wait_us)
                .map(|id| Engine::Put {
                    id,
                    supplied: 0,
                    starved: false,
                    copying: false,
                })
                .map_err(|cause| {
                    if let Some(count) = counted.puts.of(cause) {
                        count_once(
                            count,
                            &mut counted.changed,
                            &mut self.refused,
                            1 << cause as u8,
                        );
                    }
                    let room = match client.has_upload_share() {
                        true => Room::Upload,
                        false => Room::Request,
                    };
                    refused(cause, Offered::Waits(room))
                }),
            // An invalidate takes no request slot and reserves no receive box, so its wait names no room: the engine left its INVALIDATE unsent.
            Request::Invalidate { low, high } => client
                .invalidate_under(self.key, low, high)
                .map(|sent| Engine::Invalidate {
                    request: sent.request,
                    epoch: sent.epoch,
                })
                .map_err(|cause| {
                    if let Some(count) = counted.invalidates.of(cause) {
                        count_once(
                            count,
                            &mut counted.changed,
                            &mut self.refused,
                            1 << cause as u8,
                        );
                    }
                    refused(cause, Offered::Unsent)
                }),
        };
        match offered {
            Ok(engine) => {
                self.engine = engine;
                self.admission = Some(turn);
                self.state_lengths(client);
                self.count_wait(counted);
                Offered::Admitted
            }
            Err(refused) => refused,
        }
    }
}

/// The bit of [`Operation::refused`] that marks a put's first wait for a source slot, above the bit of every [`PutRefused`] cause.
const WAITED: u8 = 1 << 7;

/// ONCE A CAUSE: adds one to `count` where `marks`, the causes an engine turned one operation down for, do not hold `bit`, marks `bit`, and sets `changed`, the word of the counts. So the first refusal of an operation for a cause counts the operation, and a later one for that cause reads the mark and writes nothing. The count stands at its largest value once it has reached it.
fn count_once(count: &mut u64, changed: &mut bool, marks: &mut u8, bit: u8) {
    if *marks & bit != 0 {
        return;
    }
    *count = count.saturating_add(1);
    *changed = true;
    // A negative control's planted defect: the mark is not kept, so each later refusal for the cause counts again.
    #[cfg(test)]
    if planted(Plant::EveryRefusalCounted) {
        return;
    }
    *marks |= bit;
}

/// The puts an engine refused at admission, by cause, as the driver counts them over every endpoint. A put counts once under a cause, at the first admission offer an engine refuses for that cause: later refusals of that put for that cause add nothing, at that endpoint or at another of its slot; one put can count under more than one cause; and a turn that does not offer a put does not refuse it. So each field is the number of puts an engine refused at least once for its cause, at most the puts submitted, and tells neither how many puts waited nor how long: behind a put that an engine refused for its room, a turn offers that engine no later put while the stop stands.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PutRefusals {
    /// No session was active.
    pub no_session: u64,
    /// The engine answered `RequestPressure` to the put, `PutRefused::RequestPressure` of `Client::put`. It gives that answer where the session's slot cap, the request table or the wire generations refuse the request; where the owner stated a share for the active session's uploads and the client's live uploads number that share or more; and where the owner stated a share, at most one of the request slots in effect is left and the client's live uploads number half of the slots in effect or more, while a get holds a slot or was refused for request pressure. The live uploads are the client's, those of an ended session whose source slots the device still holds among them, and the slots in effect are the least of the session's slot cap, the request table's slots and the table's cap on one peer's live requests, half of them rounded up. The engine gives one answer for all of these, and the count does not tell them apart.
    pub request_pressure: u64,
    /// The shard's route does not admit the session's tenure.
    pub unrouted: u64,
}

impl PutRefusals {
    /// The count of `cause`, and none for the two causes that the engine returns to no put: the crossed interval and the spent request numbers are an invalidate's.
    fn of(&mut self, cause: PutRefused) -> Option<&mut u64> {
        match cause {
            PutRefused::NoSession => Some(&mut self.no_session),
            PutRefused::RequestPressure => Some(&mut self.request_pressure),
            PutRefused::Unrouted => Some(&mut self.unrouted),
            PutRefused::Interval | PutRefused::RequestNumbersSpent => None,
        }
    }
}

/// The invalidates an engine refused at admission, by the cause the engine returned, as the driver counts them over every endpoint: an invalidate once under a cause, at the first admission offer an engine refuses for that cause, as [`PutRefusals`] counts a put. An invalidate that a turn does not offer adds nothing: one that waits behind a sent invalidate of its key and interval, and one that a turn holds back behind an INVALIDATE that its endpoint's transport refused. One invalidate can count under two causes in two turns: its send finds the session's send sequence spent, which ends the session, and its next offer finds no session.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct InvalidateRefusals {
    /// No session was active.
    pub no_session: u64,
    /// The engine answered `RequestPressure` to the invalidate, `PutRefused::RequestPressure` of `Client::invalidate_under`: the session had no send sequence left, which ends the session, or the transport did not report the frame taken, because the frame failed to encode or tag or the transport refused it or failed its send. The engine gives one answer for all of them, and the count does not tell them apart. An engine that answers for no session, no route or spent request numbers reports no frame taken either, and the invalidate counts under that answer's member. The count tells what the transport reported at that offer and nothing of delivery: a frame the transport reports taken counts nothing, one that its device may hold among them.
    pub request_pressure: u64,
    /// The shard's route does not admit the session's tenure.
    pub unrouted: u64,
    /// The endpoint's client had spent its request numbers, which no later session restores.
    pub request_numbers_spent: u64,
}

impl InvalidateRefusals {
    /// The count of `cause`, and none for the crossed interval, which no invalidate of the table meets: [`Limits::admits`] refuses its submit.
    fn of(&mut self, cause: PutRefused) -> Option<&mut u64> {
        match cause {
            PutRefused::NoSession => Some(&mut self.no_session),
            PutRefused::RequestPressure => Some(&mut self.request_pressure),
            PutRefused::Unrouted => Some(&mut self.unrouted),
            PutRefused::RequestNumbersSpent => Some(&mut self.request_numbers_spent),
            PutRefused::Interval => None,
        }
    }
}

/// The driver's counts of the puts and the invalidates an engine turned down, which an operation's offer and the count of its wait write: the puts and the invalidates an engine refused at admission, each operation once a cause, and the puts whose supply an engine refused for want of a source slot, each put once. [`Counters`](super::Counters) gives each under a member of its own.
///
/// THE COUNTS STAND IN A BLOCK OF THEIR OWN, which the driver's build allocates once and charges, so a turn that counts nothing reads and writes nothing here. The gets an engine refused are a member of the driver itself. This states where the counts are allocated and no place in memory of any other member.
///
/// THE COUNTS' WORD: `changed` reads false only where no count here and no count of a refused get was written since the word was last taken, or since the driver was built. The one function that adds to a count sets it, so no count moves under a false word.
#[derive(Default)]
pub(super) struct TurnedDown {
    pub(super) puts: PutRefusals,
    pub(super) invalidates: InvalidateRefusals,
    pub(super) source_waits: u64,
    pub(super) changed: bool,
}

/// What one endpoint's engine client made of a waiting operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Offered {
    /// The engine admitted it.
    Admitted,
    /// The engine has no room for a get or a put yet; it waits at this endpoint, and the wait carries the room the engine refused it for.
    Waits(Room),
    /// The engine left an invalidate's INVALIDATE unsent and the invalidate waiting at this endpoint: the session had no send sequence left for it, its frame failed to seal, or the transport refused or failed it. The turn that made the offer names the next one within the interval of this endpoint's client.
    Unsent,
    /// The engine refused it unsent, for no session or no route, which the session policy is shown.
    Refused(Signal),
    /// The engine refused an invalidate unsent because its client has spent its request numbers. The session policy is shown nothing: the session stands, and no opening restores the numbers.
    NumbersSpent,
}
