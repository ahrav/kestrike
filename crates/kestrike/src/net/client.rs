//! The client endpoint: one owner, one authenticated session, bounded GETs that hand the application ordered fragment leases and one explicit outcome, polled on the caller's thread, where a call waits only for the shared [`ShardRoutes`] lock, held for one route merge, read or count.
//!
//! Invariants owned by this module:
//!
//! - BOUNDED: [`initialize`](Client::initialize) charges every key, session, request and upload structure once; [`poll`](Client::poll) handles at most one receive batch and stages at most `batch` request frames, which leave in at most `batch` datagrams, and steady-state get, put, poll, cancel and release allocate nothing.
//! - Every received datagram is parsed with its truncation flag and authenticated under the owner's key. Every frame but an ownership frame is admitted by the session table before any request state reads it. A response frame is then admitted by the shared shard route, which raises the shard's high-water to the session's tenure and admits the frame only while the route is Bound to that tenure; once it refuses, the poll ends the session's GETs with `SessionMismatch` and its uploads, and requests on the session are refused with `Unrouted` until a later poll finds the route Bound to the session's tenure or a READY activates another session. Ownership frames (Holder, WrongOwner, Heartbeat and ProbeReply) merge into the shard routes on authentication alone, and a repeated one merges to the route it already produced; one withdraws a binding only as a WrongOwner of the active session, admitted above every sequence that session admitted and naming its tenure, while that session made the route's latest binding admission (`ShardRoutes::reply`). A client that holds a declared shard (`Client::declare`) hands the routes the frames of that shard alone: a READY of another shard activates a session that is withheld for its whole life, and an ownership frame of another shard is dropped. A receive batch authenticates its parsed datagrams two at a time, in order, each with the verdict it gets alone.
//! - The session opens through HELLO, CHALLENGE, CONFIRM and READY. The client resends its bootstrap frame after `bootstrap_retry_us`, at most `bootstrap_attempts` times per opening or accepted CHALLENGE, so an absent owner ends the opening with [`SessionState::Failed`]; a CHALLENGE that still arrives reopens it. A resend repeats the pending handshake's CONFIRM up to [`CONFIRM_REPEATS`](super::CONFIRM_REPEATS) times and then sends a fresh HELLO, so an opening whose CONFIRM keeps mismatching restarts the handshake when `bootstrap_attempts` exceeds that bound. A GET needs the active session, and replacing a session, or spending its send sequence, ends its GETs with `SessionMismatch` and its PUTs `Unknown`, or `NotStarted` when no send call reached any of their frames.
//! - [`initialize`](Client::initialize) accepts only caps the wire can carry and a receive pool whose buffers' data room holds a complete protocol datagram, so every opening can encode its HELLO and every DATA frame can arrive whole, and whose configured control reserve holds the device ring's posted buffers plus one batch, so at initialization the data buffers that grants count and the buffers the ring and one batch hold are separate buffers. A retirement after initialization lowers the pool's data cap by one, and data leases live at that moment may exceed the cap, which leaves the reserve short by the excess until they drain ([`PacketPoolReport::reserve_shortfall`](super::PacketPoolReport::reserve_shortfall)).
//! - The caller's thread owns the client and runs it to completion: it calls [`poll`](Client::poll) in its own loop, and [`next_deadline_us`](Client::next_deadline_us) names the earliest retry, expiry or bootstrap deadline, or 0 while a frame is due and no retry clock of a refused send stands: a send call that took nothing with no error makes its frames due again one retry interval later, and a pass that ended at a call refused as recovery due leaves the frames that no call carried due at once, so every due frame has a finite deadline.
//! - Fragment leases borrow the caller's receive pool and release board, which outlive the client, so a lease stays valid after poll, timeout, cancel and close until the application drops it.

// The tests of this module and of the modules below it build in the
// library's test target, where `net`'s own `unit_test!` would give them to
// `net_unit`: the ThreadSanitizer step and the Loom lane run tests of
// `client::route_tests` and `client::route_model` there by name.
#[cfg(test)]
macro_rules! unit_test {
    ($($test:tt)*) => { $crate::library_unit_test! { $($test)* } };
}

use std::collections::VecDeque;
use std::ops::Range;
use std::sync::Arc;

use crate::storage::{CacheVersion, Crc32c, EngineBudget, EngineBudgetExceeded, SourceRange};

use super::auth::{
    Authenticated, BodyTargets, EntropyError, KeyEntry, KeyError, KeyRing, TAG_LEN, nonce_from,
    os_entropy,
};
use super::client_namespace::{ClientRequest, ClientRequests};
use super::datagram::{
    DatagramError, Datagrams, HEADER_LEN, MAX_DATAGRAM, MAX_PACKED_GETS, Outgoing, Payload, PeerId,
    Received,
};
use super::fetch::{
    Asked, FetchConfig, FetchCore, FetchCoreError, FetchLimits, FetchPressure, FetchReport,
    FragmentLease, Outcome, Releases, Terminal, Wanted,
};
use super::frame::{
    DATA_DIGEST_LEN, Direction, Frame, FrameError, Header, Kind, MAX_SLOT_CAP, MAX_WINDOW,
    OtherVersion, Status, VERSION, encode, encode_with_body_crc, mac_input_for, parse, seal,
};
use super::ownership::{OwnershipBody, Shard, Tenure, Validity};
use super::packet::{PacketLease, PacketPool};
use super::requests::{RequestId, RequestTable};
use super::serve::header;
use super::session::{Admitted, Bootstrap, Caps, RekeyError, Role, Sessions, quiescent};
use super::upload::{
    PrepareRefused, SourceSlot, SupplyRefused, UploadConfig, UploadCore, UploadOutcome,
};
use route::{Binder, Receiver, ShardRoutes};

#[cfg(test)]
thread_local! {
    /// Planted: every WrongOwner counts as the active session's newest frame, whatever session and sequence it
    /// names.
    pub(super) static UNORDERED_WITHDRAWALS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Planted: a session sends and admits responses whatever tenure its shard route is Bound to.
    pub(super) static NO_ROUTE_CHECK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
mod early_retire;
pub mod route;

/// The owner, the client's only peer.
const OWNER: PeerId = PeerId(0);

/// INVALIDATED acknowledgments the client keeps until [`Client::take_invalidated`] takes them; a full inbox drops the next one.
const INVALIDATED_INBOX: usize = 64;

/// Request datagrams one transport call carries at most.
const SEND_CHUNK: usize = 8;

/// A client's identity, caps and timing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientConfig {
    /// The owner endpoint's identifier, which every tag's domain names.
    pub endpoint: u32,
    /// The principal this client authenticates as.
    pub principal: u32,
    /// This end's request-slot and window caps, met against the owner's at bootstrap.
    pub caps: Caps,
    pub fetch: FetchConfig,
    pub upload: UploadConfig,
    /// Microseconds between bootstrap resends. For every opening to activate before it first fails, whichever HELLO is answered, the interval must be at or above the slowest time from a HELLO's send to this client's read of its CHALLENGE, the owner's answering turn within it: a poll receives ahead of its own bootstrap resend, so a CHALLENGE read in the poll at which that resend falls due still answers the HELLO it echoes, and a CHALLENGE that a poll reads behind the draw of the next bootstrap frame cannot change the handshake. A READY has longer: it activates the pending handshake where it echoes any CONFIRM of that handshake, one the client has since repeated among them, so it counts until a draw drops the handshake: the HELLO of the next opening, the draw of an abandonment, or, where `bootstrap_attempts` is above [`CONFIRM_REPEATS`](super::CONFIRM_REPEATS), the HELLO behind the CONFIRM's spent repeats, which under polls at each due time and a transport that takes each repeat in the turn that draws it comes `CONFIRM_REPEATS` + 1 intervals behind the send of the first CONFIRM. Over a path whose CHALLENGE comes later than the interval, the opening first fails with its HELLOs spent and the CHALLENGE to the last of them resumes the handshake: with one reply time for the CHALLENGE and for the READY to the first CONFIRM, the session opens `bootstrap_attempts × bootstrap_retry_us + 2 × reply time` behind the opening's first HELLO, which passes twice the opening time where twice the reply time passes `(bootstrap_attempts + 2) × bootstrap_retry_us`. The module text of the request driver's session policy (`net/driver/policy.rs`) states those limits and what a service reads beyond them.
    pub bootstrap_retry_us: u64,
    /// Bootstrap resends per opening or accepted CHALLENGE before the opening fails. The first [`CONFIRM_REPEATS`](super::CONFIRM_REPEATS) resends after a CHALLENGE repeat its CONFIRM and later ones send a fresh HELLO, so a restart needs a limit above that bound.
    pub bootstrap_attempts: u32,
    /// Datagrams one poll receives at most, and request frames one poll stages at most; the staged frames leave in at
    /// most `batch` datagrams.
    pub batch: u32,
}

impl ClientConfig {
    /// Holds the fetch and the upload retry interval to at least one microsecond each, the fetch interval first. Each core sets a request's next retry a multiple of its interval behind the time at which it sets it, so an interval of zero removes the wait and each poll finds the retry due again with no time passed: an unanswered GET, or an upload whose control sends are taken and unanswered, can then exhaust its retries in consecutive polls ahead of its deadline, the GET ending as one whose owner does not answer and the upload `Unknown`. The check sets no upper end and reads no other field, `bootstrap_retry_us` among them: the request driver's session policy holds that interval above zero, and a client built without the driver takes it as given. [`Client::initialize`] runs it ahead of every other check.
    ///
    /// # Errors
    ///
    /// The field of the interval that is zero.
    pub const fn check_retry_intervals(&self) -> Result<(), ClientConfigField> {
        if self.fetch.retry_us == 0 {
            return Err(ClientConfigField::FetchRetryUs);
        }
        if self.upload.retry_us == 0 {
            return Err(ClientConfigField::UploadRetryUs);
        }
        Ok(())
    }

    /// The bytes a client of this configuration charges for its own state over a request table of `slots` request slots for `peers` peers that each hold at most `peer_cap` live requests, in the order [`Client::initialize`] charges the three: the turn's scratch, for each datagram of `batch` a received lease, its description, a send header, an asked request and a staged frame, with the INVALIDATED inbox; the wire slots, by [`ClientRequests::charge_of`], `None` where their bytes pass `usize`; and the upload core, by [`UploadCore::charge`]. The client charges its keys and its sessions ahead of the scratch and its fetch core between the wire slots and the upload core, each by its own function. The function sizes and nothing else: it reads no transport and builds nothing, so a caller sums a client's charges ahead of any allocation.
    pub fn charges(&self, slots: u32, peers: u16, peer_cap: u32) -> (usize, Option<usize>, usize) {
        let staged = size_of::<Option<PacketLease<'_>>>()
            + size_of::<Received>()
            + HEADER_LEN
            + TAG_LEN
            + size_of::<Asked>()
            + size_of::<Staged>();
        let scratch = self.batch as usize * staged + INVALIDATED_INBOX * size_of::<Invalidated>();
        let wires = ClientRequests::charge_of(peers, peer_cap, slots);
        (scratch, wires, UploadCore::charge(slots))
    }
}

/// The field of [`ClientConfig`] that [`ClientConfig::check_retry_intervals`] refuses, which [`ClientError::Config`] carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientConfigField {
    /// `fetch.retry_us`.
    FetchRetryUs,
    /// `upload.retry_us`.
    UploadRetryUs,
}

/// The memory a client borrows or takes: the receive pool and release board outlive it, and the request table moves into it.
pub struct ClientMemory<'m> {
    pub receive: &'m PacketPool<'m>,
    pub releases: &'m Releases,
    pub requests: RequestTable<ClientRequest>,
    pub sources: Box<[SourceSlot<'m>]>,
    /// The shard routes every client of the application shares, so all their sessions raise one high-water per shard.
    pub routes: Arc<ShardRoutes>,
}

/// Why a client could not be initialized.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientError {
    Entropy(EntropyError),
    Keys(KeyError),
    Fetch(FetchCoreError),
    Budget(EngineBudgetExceeded),
    /// A retry interval is under its minimum of one microsecond, as [`ClientConfig::check_retry_intervals`] judges it; the field names the interval.
    Config(ClientConfigField),
    /// The batch is zero.
    Batch,
    /// A session cap lies outside the wire's range: slots in `1..=MAX_SLOT_CAP`, window in `1..=MAX_WINDOW`.
    Caps,
    /// The receive pool holds fewer data buffers than the fetch core promises (`data_cap` below `boxes`), a control reserve smaller than the device ring plus one batch (`reserve` below `ring + batch`), or a data room shorter than a complete protocol datagram (`data_room` below [`MAX_DATAGRAM`]). The six values are what the three bounds read, so a reader tells which bound failed and by how much. `ring` is the transport's [`rx_ring`](Datagrams::rx_ring), which no configuration states: a started port reports it.
    Pool {
        data_cap: u32,
        boxes: u32,
        reserve: u32,
        ring: u32,
        batch: u32,
        data_room: u32,
    },
}

/// A refused initialization: why, and the transport it was given. The initializer read the transport's receive ring size and nothing else of it, so the caller holds it as it stood before the call. It may own a started port, which the caller reuses or stops.
#[must_use = "the refusal holds the transport the caller must reuse or stop"]
pub struct ClientRefusal<D> {
    pub error: ClientError,
    pub transport: D,
}

impl<D> std::fmt::Debug for ClientRefusal<D> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClientRefusal")
            .field("error", &self.error)
            .finish_non_exhaustive()
    }
}

/// Where the client's session stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionState {
    /// No session was asked for, or a rekey ended every session and handshake and none was asked for since.
    Idle,
    /// A handshake is under way; an active session, if any, still serves GETs while the shard route admits it.
    Opening,
    Active,
    /// The last opening spent its resends, the session table refused its HELLO or a resend, or [`Client::abandon_opening`] ended it; an active session, if any, still serves GETs while the shard route admits it.
    Failed,
}

/// Why a GET was refused before it started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GetRefused {
    /// No session is active.
    NoSession,
    /// The receive buffers the GET's window needs are reserved by other requests or held leases.
    ReceivePressure,
    /// Every request slot, this peer's share of them, or every wire slot below the session's slot cap is live, or the release board issued its last wire generation.
    RequestPressure,
    /// The active session's tenure is not the shard route's Bound tenure: the route is a Candidate, Conflict
    /// or Dark, is Bound to another tenure, or the shard routes hold no route for the shard.
    Unrouted,
}

/// GETs refused at admission, by [`GetRefused`] cause.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AdmissionRefusals {
    pub no_session: u64,
    pub receive_pressure: u64,
    pub request_pressure: u64,
    pub unrouted: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PutRefused {
    NoSession,
    RequestPressure,
    /// The client rejects an INVALIDATE whose `low` exceeds its `high`, including retries with the same interval.
    Interval,
    /// As [`GetRefused::Unrouted`].
    Unrouted,
    /// An earlier [`Client::invalidate`] call took the last request field, `u64::MAX`, whether or not the transport took its frame. Each later invalidate that has a session, a route and an ordered interval is refused so, ahead of the session's send sequence and with no frame sent, and no later session restores the field. [`Client::put`] never returns it.
    RequestNumbersSpent,
}

/// What one poll did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PollReport {
    pub received: u32,
    /// Of `received`, the datagrams of this poll's receive batch that the client did not drop: each came from the owner, parsed, authenticated, was admitted by the session table and the shard route and was handed to the core its kind reaches. By kind: a CHALLENGE the session table takes; a READY that activates a session, and a copy of the standing session's READY, which counts with no sequence check; a PARKED or ERROR the session admits at its sequence and the shard route admits, whether or not a live GET takes it, and a DATA frame so admitted unless a live GET wants it and its body crc fails; a PUT frame of the five kinds an owner sends that the session and the route admit and the upload core takes; an INVALIDATED so admitted that the inbox has room for; and an ownership frame of the other three kinds (WRONG OWNER, HEARTBEAT, PROBE REPLY) the shard routes take, which counts with no sequence check. A HOLDER the shard routes take counts in `holders` alone. A kind only a client sends never counts. `Client::receive_batch` alone writes the count, from the value that decides `dropped` for the same datagram, so a received datagram counts in at most one of `accepted` and `dropped`, and a frame left unsent because its session ended or its send sequence ran out counts in `dropped` alone.
    pub accepted: u32,
    /// Datagrams the transport took, a packed datagram once.
    pub sent: u32,
    /// Datagrams dropped as from another peer, truncated, unparseable, unauthenticated, of an unexpected kind, failing the body crc, refused by the session table, the upload core or the shard route, or ownership frames for a shard the full route table does not hold or, at a client that holds a declared shard, for another shard than that one; and frames left unsent because their session ended or its send sequence ran out.
    pub dropped: u32,
    /// Of `dropped`, frames the shard routes refused: response frames on a session whose tenure the route does not admit, and ownership frames for a shard the full table does not hold. At a client that holds a declared shard (`Client::declare`), also the frames that reach no route: each response frame that the session table admits on a session whose READY named another shard, and each ownership frame of another shard.
    pub unrouted: u32,
    /// The transport refused a send, which stays due for the next poll.
    pub blocked: bool,
    /// The transport failed the receive or a send, or a frame failed to encode or tag; the error number of the last failure, when it had one.
    pub failed: Option<Option<i32>>,
    /// `other_version` records the wire versions from the last `FrameError::Version` for an owner datagram in this poll: `found` comes from the datagram and `spoken` is `VERSION`. The datagram also counts in `dropped`.
    pub other_version: Option<OtherVersion>,
    /// The poll counts each HOLDER frame a shard route takes only in `holders`.
    pub holders: u32,
    /// The poll reports `withheld = true` only when it first withholds the active session and ends its GETs and uploads because the shard route does not bind its tenure.
    pub withheld: bool,
    /// GETs this poll decided, whose terminal observations [`Client::terminal`] then gives. A GET that
    /// [`Client::cancel`] or [`Client::close`] ends counts in the fetch report's outcomes alone.
    /// The close consumes the client with that report, so callers read [`Client::fetch_report`] before closing.
    pub decided: u32,
}

/// A client endpoint over transport `D`, borrowing its receive pool and release board for `'m`.
pub struct Client<'m, D> {
    config: ClientConfig,
    crc: Crc32c,
    transport: D,
    ring: KeyRing,
    sessions: Sessions,
    requests: ClientRequests<'m>,
    fetch: FetchCore<'m>,
    refused: AdmissionRefusals,
    upload: UploadCore<'m>,
    receive: &'m PacketPool<'m>,
    routes: Arc<ShardRoutes>,
    /// The shard that the request driver declared for this client's endpoint, `None` for a client that no driver built. A client that holds one hands the shard routes the frames of that shard alone, as [`declare`](Self::declare) states.
    declared: Option<Shard>,
    /// The shard the last activating READY named, `None` before the first one; read only beside the active session's
    /// tenure. It is the READY's word also where the client holds another declared shard, so the observer gives it.
    shard: Option<Shard>,
    /// The index of `shard`'s slot in the shard routes, at which `routable` reads the tenure the route publishes. The READY that binds `shard` stores it; it is `None` before the first such READY, for a shard the full route table does not hold and for a shard other than the declared one. Such a shard has no route of this client's, so `routable` returns false while this is `None`.
    route_slot: Option<usize>,
    /// Set when the poll ends the active session's GETs and uploads because the shard route stopped admitting its
    /// tenure. The READY that activates the next session clears it, and so does a later poll that finds the route bound
    /// to the session's tenure again. A READY that names another shard than the declared one sets it, and it then
    /// stands for that session's whole life, whatever the table binds.
    withheld: bool,
    /// The first wire generation of the active session. The release board issues generations in order across sessions, so every request admitted under the active session carries one at or above it and every request of an earlier session one below it; owner epochs repeat across owner boots and cannot tell the two apart.
    session_wires: u64,
    /// Receive slots for one batch, empty between polls.
    scratch: Box<[Option<PacketLease<'m>>]>,
    meta: Box<[Received]>,
    /// The encoded and tagged request frames of one send batch, `batch` of them kept between polls.
    frames: Box<[[u8; HEADER_LEN]]>,
    /// `header_tags[i]` holds the header tag of `frames[i]` when `frames[i]` is a sealed PUT DATA frame.
    header_tags: Box<[[u8; TAG_LEN]]>,
    /// What each frame staged in `frames` asks, in order, kept between polls at its full capacity.
    asked: Vec<Asked>,
    staged: Vec<Staged>,
    state: SessionState,
    /// The bootstrap frame waiting to be sent.
    bootstrap: Option<Bootstrap>,
    bootstrap_due_us: u64,
    /// Bootstrap frames sent or lost since the latest opening or accepted CHALLENGE, the first included; 64 bits wide, so it passes any `u32` resend budget without wrapping.
    bootstrap_sent: u64,
    /// When a frame is retried at the latest that a send call left with the
    /// client this turn by taking nothing with no error:
    /// one bootstrap retry out for a HELLO or CONFIRM, one fetch retry out
    /// for a GET frame, one upload retry out for a PUT frame, and the lesser
    /// of the two when the refused range holds both. A turn whose PUT DATA
    /// frames failed to seal and whose sealed frames the transport took sets
    /// one upload retry out.
    /// The deadline bounds the caller's sleep after a refusal. Nothing else
    /// sets it: a call that the transport refuses as recovery due
    /// ([`DatagramError::RecoveryDue`]) ends its pass and arms no clock, so the
    /// frames that no call carried are due at once, behind the reclaim that
    /// runs the recovery.
    refused_retry_us: Option<u64>,
    /// Whether the latest pass that made a send call ended at a call that the transport refused as recovery due ([`DatagramError::RecoveryDue`]): the call for a HELLO or CONFIRM, or a call for request frames. Each pass clears it ahead of its first call. The pass itself reads it, and arms no retry clock where it is set; [`close`](Self::close) clears it ahead of its passes, since a pass with nothing to send leaves it, and ends at the pass that sets it.
    recovery_due: bool,
    /// Whether the upload core takes the next contested lone send: a poll with one send left after any bootstrap frame while both the fetch and upload cores may have a frame due. Each contested poll flips it, so the two cores take those sends in turn.
    lone_send_to_upload: bool,
    get_waits: bool,
    /// The last request field that an invalidate call took, 0 before the first.
    invalidate_request: u64,
    /// The client retains up to [`INVALIDATED_INBOX`] INVALIDATED acknowledgments until [`Client::take_invalidated`] consumes them.
    invalidated: VecDeque<Invalidated>,
}

/// An INVALIDATED the owner sent: the key and the inclusive version interval of the INVALIDATE it acknowledges, with the epoch of the session that admitted it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Invalidated {
    pub request: u64,
    pub key: [u8; 32],
    pub low: u64,
    pub high: u64,
    /// The epoch of the session the frame was admitted under, read from the frame's header: the admission held that header's epoch and both boot nonces to the client's active session, so the frame came under the session that stood when it arrived. An epoch names a session inside one owner boot, and the session an owner opens behind its restart can bear an epoch an earlier boot's session bore.
    pub epoch: u64,
}

/// What [`Client::invalidate_under`] returns for an INVALIDATE the transport took: the request field the call took, and the epoch of the session that sent the frame, which an [`Invalidated`] admitted under that session repeats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidateSent {
    pub request: u64,
    pub epoch: u64,
}

/// What [`Client::observe`] reads of the client's session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionObserved {
    pub state: SessionState,
    /// The activating READYs the client accepted over its life. A copy of the standing session's READY is none.
    pub activations: u64,
    /// The active session, as its READY declared it; `None` while the session table holds no active session. A session whose send sequence was spent is gone from the table, so this reads `None` there while `state` still reads `Active`.
    pub active: Option<ActiveSession>,
}

/// The active session as the READY that activated it declared it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActiveSession {
    /// The owner's boot nonce, which differs between two boots of one owner.
    pub owner_nonce: [u8; 16],
    /// The shard the READY named. It is kept whether or not that READY reached the shard routes: a client that holds a declared shard hands the routes a READY of that shard alone.
    pub shard: Shard,
    /// The tenure the READY named.
    pub tenure: Tenure,
}

impl<'m, D: Datagrams<'m>> Client<'m, D> {
    /// Initializes a client over `transport` with `keys` at `key_epoch`, drawing a boot nonce and charging its keys, sessions and request structures to `budget`. The send scratch it charges holds `batch` staged frames. The caller supplies a `transport` whose sends carry a header of up to [`MAX_PACKED_GETS`] frames of [`HEADER_LEN`] bytes whole; the checks below cover the receive pool and leave that header length to the caller.
    ///
    /// # Errors
    ///
    /// A [`ClientRefusal`] that holds the cause and `transport`: `Config` for a fetch or an upload retry interval under one microsecond, naming its field, as [`ClientConfig::check_retry_intervals`] judges the two ahead of every other check, `Batch` for a zero batch, `Caps` for a session cap outside the wire's range, `Pool` for a receive pool whose data cap is below `fetch.boxes`, whose control reserve is below the transport's [`rx_ring`](Datagrams::rx_ring) plus `batch`, or whose data room is shorter than [`MAX_DATAGRAM`], `Entropy` when no boot nonce is available, `Keys` for a refused key set, `Fetch` when the request structures are refused, or `Budget`. On every error `budget` is unchanged, `memory` is consumed, and the refusal returns `transport` as it was given, read through its `rx_ring` alone.
    ///
    /// The caller builds again over the returned transport, with a new [`ClientMemory`], or ends the transport's use. To end a native [`Burst`](crate::native::Burst) it takes the port back with [`Burst::into_port`](crate::native::Burst::into_port), stops the port for the device's stop proof, releases each packet mempool with that proof and then undoes the arena's registration.
    pub fn initialize(
        config: ClientConfig,
        memory: ClientMemory<'m>,
        transport: D,
        keys: &[KeyEntry<'_>],
        key_epoch: u32,
        budget: &mut EngineBudget,
    ) -> Result<Self, ClientRefusal<D>> {
        Self::initialize_with_nonce(
            config, memory, transport, keys, key_epoch, budget, os_entropy,
        )
    }

    /// [`initialize`](Self::initialize) with the boot nonce filled by
    /// `nonce` where `initialize` reads the operating system's entropy:
    /// `nonce` runs only after the `Config`, `Batch`, `Caps` and `Pool` checks
    /// pass and before the keys load.
    ///
    /// # Errors
    ///
    /// As [`initialize`](Self::initialize): a [`ClientRefusal`] that holds the cause and `transport` as it was given, for the caller to build over again or to stop.
    pub(super) fn initialize_with_nonce(
        config: ClientConfig,
        memory: ClientMemory<'m>,
        transport: D,
        keys: &[KeyEntry<'_>],
        key_epoch: u32,
        budget: &mut EngineBudget,
        nonce: impl FnOnce(&mut [u8; 16]) -> Result<(), EntropyError>,
    ) -> Result<Self, ClientRefusal<D>> {
        let batch = config.batch as usize;
        // Every check and every charged build runs here, once, over a borrow of the transport that reads its receive ring alone. The transport is whole at their end and moves to the client or to the refusal. The checks stand in this function, in a closure called at once, because the reach register `verification/reach/net.json` names this function as the site of each cause.
        let built = (|| {
            config
                .check_retry_intervals()
                .map_err(ClientError::Config)?;
            if config.batch == 0 {
                return Err(ClientError::Batch);
            }
            if !(1..=MAX_SLOT_CAP).contains(&config.caps.slots)
                || !(1..=MAX_WINDOW).contains(&config.caps.window)
            {
                return Err(ClientError::Caps);
            }
            let (data_cap, reserve) = (memory.receive.data_cap(), memory.receive.control_reserve());
            let (ring, data_room) = (transport.rx_ring(), memory.receive.report().data_room);
            let boxes = config.fetch.boxes;
            if data_cap < boxes
                || u64::from(reserve) < u64::from(ring) + u64::from(config.batch)
                || (data_room as usize) < MAX_DATAGRAM
            {
                return Err(ClientError::Pool {
                    data_cap,
                    boxes,
                    reserve,
                    ring,
                    batch: config.batch,
                    data_room,
                });
            }
            let nonce = nonce_from(nonce).map_err(ClientError::Entropy)?;
            let mut staged = *budget;
            let ring = KeyRing::load(&[config.principal], keys, key_epoch, &mut staged)
                .map_err(ClientError::Keys)?;
            let sessions = Sessions::new(Role::Client, nonce, config.caps, 1, &mut staged)
                .map_err(ClientError::Budget)?;
            // The scratch's bytes are the first of the client's own charges, by the function a caller sums them with.
            let table = &memory.requests;
            let (scratch_bytes, ..) =
                config.charges(table.slots(), table.peers(), table.peer_cap());
            staged.charge(scratch_bytes).map_err(ClientError::Budget)?;
            let mut requests = ClientRequests::new(memory.requests, memory.releases, &mut staged)
                .map_err(ClientError::Fetch)?;
            let fetch = FetchCore::new(config.fetch, &mut requests, &mut staged)
                .map_err(ClientError::Fetch)?;
            let upload = UploadCore::new(config.upload, memory.sources, &mut requests, &mut staged)
                .map_err(ClientError::Fetch)?;
            Ok((staged, ring, sessions, requests, fetch, upload))
        })();
        let (staged, ring, sessions, requests, fetch, upload) = match built {
            Ok(built) => built,
            Err(error) => return Err(ClientRefusal { error, transport }),
        };
        *budget = staged;
        Ok(Self {
            config,
            crc: Crc32c::detect(),
            transport,
            ring,
            sessions,
            requests,
            fetch,
            upload,
            receive: memory.receive,
            routes: memory.routes,
            declared: None,
            shard: None,
            route_slot: None,
            withheld: false,
            session_wires: 0,
            scratch: std::iter::repeat_with(|| None).take(batch).collect(),
            meta: vec![Received::default(); batch].into_boxed_slice(),
            frames: vec![[0; HEADER_LEN]; batch].into_boxed_slice(),
            header_tags: vec![[0; TAG_LEN]; batch].into_boxed_slice(),
            asked: Vec::with_capacity(batch),
            staged: Vec::with_capacity(batch),
            state: SessionState::Idle,
            bootstrap: None,
            bootstrap_due_us: 0,
            bootstrap_sent: 0,
            refused_retry_us: None,
            recovery_due: false,
            refused: AdmissionRefusals::default(),
            lone_send_to_upload: true,
            get_waits: false,
            invalidate_request: 0,
            invalidated: VecDeque::with_capacity(INVALIDATED_INBOX),
        })
    }

    /// Declares `shard` as the shard of this client's endpoint: from here on the client hands the shared shard routes the frames of that shard alone. The request driver calls it once at its build, with the shard that the endpoint's slot declares, ahead of the client's first poll, so no session stands at the call; a client that no driver built holds no declared shard and hands the routes every frame.
    ///
    /// A READY that names another shard is accepted and activates its session, and [`observe`](Self::observe) gives the shard it named, so the driver's READY check sets its slot's fault. That READY reaches no route and takes no place of the table, and its session is withheld from it on and for its whole life, whatever tenure the table binds for that shard: each response that the session table admits on it is dropped and counted in [`PollReport::unrouted`], and it sends no request. An ownership frame that names another shard is dropped and counted there, ahead of the session table's word on a WRONG OWNER.
    ///
    /// The check adds no merge and changes none, so it keeps RouteMonotonic: each shard's high-water still never decreases in `(g, a)`. What it adds is that an endpoint raises the route of its slot's declared shard alone, so no frame of this endpoint takes the route from the owner that another slot declares.
    pub(super) fn declare(&mut self, shard: Shard) {
        self.declared = Some(shard);
    }

    pub fn state(&self) -> SessionState {
        self.state
    }

    #[cfg(test)]
    pub(super) fn routes(&self) -> &Arc<ShardRoutes> {
        &self.routes
    }

    /// The epoch of this client's active session with the owner, if any.
    #[cfg(test)]
    pub(super) fn session_epoch(&self) -> Option<u64> {
        self.sessions.active(OWNER).map(|admitted| admitted.epoch)
    }

    /// This client's session counters, among them the frames refused for
    /// naming a session other than the active one.
    #[cfg(test)]
    pub(super) fn session_report(&self) -> super::session::SessionReport {
        self.sessions.report()
    }

    /// The bootstrap send count since the latest opening or accepted CHALLENGE.
    #[cfg(test)]
    pub(super) fn bootstrap_sent(&self) -> u64 {
        self.bootstrap_sent
    }

    /// Sets the bootstrap send count to `sent`, so a test reaches the count's limit without that many sends.
    #[cfg(test)]
    pub(super) fn seed_bootstrap_sent(&mut self, sent: u64) {
        self.bootstrap_sent = sent;
    }

    /// Sets the last request field that an invalidate call took to `request`, so a test reaches the field's last value without that many calls.
    #[cfg(test)]
    pub(super) fn seed_invalidate_request(&mut self, request: u64) {
        self.invalidate_request = request;
    }

    /// This client's boot nonce, which every session it opens carries.
    #[cfg(test)]
    pub(super) fn boot_nonce(&self) -> [u8; 16] {
        self.sessions.nonce()
    }

    /// Opens a session, or a fresh one beside the active session, at `now_us`; the next poll sends its HELLO.
    pub fn session(&mut self, now_us: u64) {
        match self.sessions.hello(OWNER) {
            Ok(hello) => {
                self.bootstrap = Some(hello);
                self.bootstrap_due_us = now_us;
                self.bootstrap_sent = 0;
                self.state = SessionState::Opening;
            }
            Err(_) => self.state = SessionState::Failed,
        }
    }

    /// Ends a pending opening and leaves the active session; a client whose state is not [`SessionState::Opening`] is left as it is, a `Failed` one among them, whose session table can still hold the handshake of a resend train that ended in a CONFIRM: a READY to a CONFIRM of that train still activates behind the call, as it does through the backoff. The waiting bootstrap frame is discarded and the state reads [`SessionState::Failed`]. The session table draws the next bootstrap sequence for a HELLO that is never sent, which also drops the pending handshake, so each CHALLENGE that answers a HELLO of the ended opening is refused as stale and each READY of it as a mismatch, and the opening stays ended; the next [`session`](Self::session) starts a handshake of its own. At the session table's last bootstrap sequence that draw retires the peer instead, which refuses every reply as `Retired` and ends the active session too, as the next opening's own draw would.
    pub fn abandon_opening(&mut self) {
        if self.state != SessionState::Opening {
            return;
        }
        self.bootstrap = None;
        self.state = SessionState::Failed;
        // A refusal here is a retired peer or a spent bootstrap sequence, for which no reply is accepted either. At the table's last bootstrap sequence the draw itself retires the peer, which ends the active session too, as the next opening's own draw would.
        let _unsent = self.sessions.hello(OWNER);
    }

    /// What [`rekey`](Self::rekey) would answer for `entries` at `key_epoch`, with nothing changed: it reads the census of this client's own request table and asks the key ring whether it would take the entries. A caller that rekeys several clients asks each of them here first, and a `rekey` that follows with no other call on this client between the two does not refuse.
    ///
    /// # Errors
    ///
    /// As [`rekey`](Self::rekey) refuses: `Busy` with the census while a request is active or draining, else `Keys` as the ring refuses the entries, a replacement at the ring's own key epoch among them.
    pub fn can_rekey(&self, entries: &[KeyEntry<'_>], key_epoch: u32) -> Result<(), RekeyError> {
        quiescent(self.requests.table().census())?;
        (self.ring.replaceable(entries, key_epoch)).map_err(RekeyError::Keys)
    }

    /// Re-keys this quiescent client in place, over [`Sessions::rekey`]: the ring holds `entries` at `key_epoch`, every session and pending handshake has ended, and the client's next HELLO bears the boot nonce `nonce`, which its caller holds to no zero. The active session ends as a replaced one does, with the reports it still owed of its retired requests. The bootstrap frame that waited to leave belonged to an ended handshake and is discarded, with the retry time of a send that the transport refused, and the state reads [`SessionState::Idle`], as on a client that asked for no session. So no frame leaves under the earlier key epoch behind the call, a frame that arrives under it is dropped at the ring's epoch check, and the next session is the one a later [`session`](Self::session) opens. The count of activating READYs, the request fields and every charged array stay.
    ///
    /// # Errors
    ///
    /// `Busy` with the census while a request is active or draining, else `Keys` as the ring refuses the entries; either leaves the client as it was.
    pub fn rekey(
        &mut self,
        entries: &[KeyEntry<'_>],
        key_epoch: u32,
        nonce: [u8; 16],
    ) -> Result<(), RekeyError> {
        let census = self.requests.table().census();
        let ended = self.sessions.active(OWNER);
        (self.sessions).rekey(&mut self.ring, entries, key_epoch, nonce, census)?;
        if let Some(session) = ended {
            end_requests(
                &mut self.fetch,
                &mut self.upload,
                &mut self.requests,
                session.epoch,
            );
        }
        self.bootstrap = None;
        // A send the transport refused bore a frame of a session or a handshake that ended here, so its retry names a time for nothing.
        self.refused_retry_us = None;
        self.state = SessionState::Idle;
        Ok(())
    }

    /// Transmission requires an active session, its nonces, and a shard. The WHO HOLDS frame names the shard and session tenure, carries the session's nonces and epoch, and uses sequence 0 to preserve the session's send sequence. `who_holds` returns `true` exactly when the transport takes the frame.
    pub fn who_holds(&mut self) -> bool {
        let nonces = self.sessions.nonces(OWNER);
        let (Some(active), Some((owner_nonce, client_nonce)), Some(shard), Ok(validity)) = (
            self.sessions.active(OWNER),
            nonces,
            self.shard,
            Validity::new(0),
        ) else {
            return false;
        };
        let question = OwnershipBody {
            shard,
            volume: None,
            tenure: self.sessions.tenure(OWNER),
            report_age_us: 0,
            responder: None,
            validity,
        };
        let mut body = [0; OwnershipBody::FIXED_LEN];
        if question.encode(Kind::WhoHolds, &mut body).is_err() {
            return false;
        }
        let header = Header {
            principal: self.config.principal,
            key_epoch: self.ring.epoch(),
            owner_nonce,
            client_nonce,
            epoch: active.epoch,
            datagram_len: body.len() as u32,
            ..header(Kind::WhoHolds, 0, [0; 32])
        };
        let (crc, endpoint) = (self.crc, self.config.endpoint);
        transmit(
            crc,
            &self.ring,
            &mut self.transport,
            endpoint,
            &header,
            &body,
        ) == Sent::Taken
    }

    /// Starts a GET for `key` under the active session, accepting at most `metadata_cap` and `body_cap` bytes, with the deadline `now_us + wait_us`, saturating. The client ends nothing between its polls: the first [`poll`](Self::poll) at or past the deadline ends a request that is still undecided, `TimedOut`, at that poll's time, which is later than the deadline where the caller polls late; an answer, an ERROR, a cancel, the session's end or a spent retry count can end it sooner. Each GET frame carries the time left to the deadline when it is sent, as a count of milliseconds in the wire's 32-bit wait field, rounded up and held to the field's range, 1 to `u32::MAX`, about 49.7 days: a frame sent while more than that is left names `u32::MAX` milliseconds, and a later frame names what is left then. The field's range shortens no deadline here. The owner bounds its own wait for the request by the time a frame names and by its longest wait.
    ///
    /// # Errors
    ///
    /// `NoSession` without an active session, `Unrouted` while the shard route does not admit the active session's tenure, `ReceivePressure`, or `RequestPressure` when the table, the peer's share, the session's slot cap or the wire generations refuse the request.
    pub fn get(
        &mut self,
        key: [u8; 32],
        metadata_cap: u32,
        body_cap: u32,
        now_us: u64,
        wait_us: u64,
    ) -> Result<RequestId, GetRefused> {
        self.get_intended(key, metadata_cap, body_cap, now_us, now_us, wait_us)
    }

    /// [`get`](Self::get) for a request the caller intended to arrive at `intended_us`. Its terminal
    /// observation keeps `intended_us`, which precedes the admission at `now_us` when the caller lagged. A
    /// refusal counts under its cause in [`refusals`](Self::refusals); [`get`](Self::get) passes
    /// `intended_us = now_us`.
    ///
    /// # Errors
    ///
    /// As for [`get`](Self::get).
    pub fn get_intended(
        &mut self,
        key: [u8; 32],
        metadata_cap: u32,
        body_cap: u32,
        intended_us: u64,
        now_us: u64,
        wait_us: u64,
    ) -> Result<RequestId, GetRefused> {
        let limits = FetchLimits {
            metadata_cap,
            body_cap,
            wait_us,
            intended_us,
        };
        let admitted = self.admit(key, limits, now_us);
        if let Err(refused) = admitted {
            let cause = match refused {
                GetRefused::NoSession => &mut self.refused.no_session,
                GetRefused::ReceivePressure => &mut self.refused.receive_pressure,
                GetRefused::RequestPressure => &mut self.refused.request_pressure,
                GetRefused::Unrouted => &mut self.refused.unrouted,
            };
            *cause += 1;
        }
        admitted
    }

    /// Whether the shard route lets the active session send. A session sends while the route is Bound to its tenure,
    /// which is when its responses are admitted, and `withheld` is clear; a session without a READY-bound shard and
    /// tenure sends nothing.
    #[inline(always)]
    fn routable(&self) -> bool {
        #[cfg(test)]
        if NO_ROUTE_CHECK.with(std::cell::Cell::get) {
            return true;
        }
        match (self.shard, self.sessions.tenure(OWNER)) {
            (Some(shard), Some(tenure)) => {
                !self.withheld
                    && self
                        .route_slot
                        .is_some_and(|at| self.routes.bound_at(at, shard, tenure))
            }
            _ => false,
        }
    }

    fn admit(
        &mut self,
        key: [u8; 32],
        limits: FetchLimits,
        now_us: u64,
    ) -> Result<RequestId, GetRefused> {
        let session = self.sessions.active(OWNER).ok_or(GetRefused::NoSession)?;
        if !self.routable() {
            return Err(GetRefused::Unrouted);
        }
        let admitted = self
            .fetch
            .fetch(&mut self.requests, session, key, limits, now_us)
            .map_err(|pressure| match pressure {
                FetchPressure::Receive => GetRefused::ReceivePressure,
                FetchPressure::Identity(_) => GetRefused::RequestPressure,
            });
        self.get_waits = admitted == Err(GetRefused::RequestPressure);
        admitted
    }

    /// Starts an upload of `key` at cache `version` under the active session, ending by `now_us + wait_us`; its BEGIN names `version`. Uploads and GETs share this client's request table.
    ///
    /// The owner rejects a version 0 upload with [`Status::Covered`](super::Status::Covered), reported as [`UploadOutcome::Failed`], when its coverage holds any interval of `key`, including intervals above 0. For a nonzero version, coverage causes rejection when an interval contains the upload's version.
    ///
    /// The owner rejects every version with [`Status::AttemptExhausted`](super::Status::AttemptExhausted) when it knows `key`'s coverage page is saturated.
    ///
    /// # Errors
    ///
    /// `NoSession` without an active owner session, `Unrouted` as for [`get`](Self::get), and `RequestPressure` when live uploads fill the session's upload share, or when the session's slot cap, the request table or the wire generations refuse the request.
    pub fn put(
        &mut self,
        key: [u8; 32],
        version: CacheVersion,
        now_us: u64,
        wait_us: u64,
    ) -> Result<RequestId, PutRefused> {
        let session = self.sessions.active(OWNER).ok_or(PutRefused::NoSession)?;
        if !self.routable() {
            return Err(PutRefused::Unrouted);
        }
        if self.uploads_hold_their_share() {
            return Err(PutRefused::RequestPressure);
        }
        self.upload
            .put(&mut self.requests, session, key, version, now_us, wait_us)
            .map_err(|_| PutRefused::RequestPressure)
    }

    pub(super) fn has_upload_share(&self) -> bool {
        (self.sessions.active(OWNER)).is_some_and(|session| self.upload.share(session.epoch) > 0)
    }

    fn uploads_hold_their_share(&self) -> bool {
        self.sessions.active(OWNER).is_some_and(|session| {
            self.upload
                .holds_share(&self.requests, session, self.get_waits)
        })
    }

    /// The client sends an INVALIDATE for `key`'s versions `low..=high` under the active owner session and returns the request field when the transport takes the frame. The client sends the frame once; retrying is the caller's. The INVALIDATE or its INVALIDATED can be lost on the link or dropped at this client's full inbox, and an owner that retires this client's session, whose authority ends or whose device is lost drops each INVALIDATED it has not sent, so the caller resends with a new `invalidate` call, which returns a new request field, until [`Client::take_invalidated`] returns an [`Invalidated`] carrying that request. An owner's full reply ring loses no INVALIDATED of a session that is still this client's active one at the owner: the owner keeps the answer and offers it to the ring again once the ring has room.
    ///
    /// To include every version through `high` in the INVALIDATE, the caller sends `0..=high`.
    ///
    /// # Errors
    ///
    /// The client returns `NoSession` when the active owner session or its nonces are unavailable, `Unrouted` as for [`get`](Self::get), `Interval` when `low > high`, `RequestNumbersSpent` once a call has taken the last request field, and `RequestPressure` when sequence allocation fails or the transport refuses or fails the frame. A call takes its request field once the session has given it a send sequence, whether or not the transport then takes the frame, so refused and failed frames count toward the last field.
    pub fn invalidate(&mut self, key: [u8; 32], low: u64, high: u64) -> Result<u64, PutRefused> {
        let active = self.sessions.active(OWNER).ok_or(PutRefused::NoSession)?;
        if !self.routable() {
            return Err(PutRefused::Unrouted);
        }
        let Self {
            sessions,
            ring,
            transport,
            config,
            crc,
            fetch,
            upload,
            requests,
            ..
        } = self;
        let (owner_nonce, client_nonce) = sessions.nonces(OWNER).ok_or(PutRefused::NoSession)?;
        if low > high {
            return Err(PutRefused::Interval);
        }
        // The last request field is used once. The refusal stands ahead of the send sequence, so it takes nothing of the session.
        if self.invalidate_request == u64::MAX {
            return Err(PutRefused::RequestNumbersSpent);
        }
        // A spent send sequence ends the session, so its requests end with it.
        let Ok(sequence) = sessions.next_sequence(OWNER) else {
            end_requests(fetch, upload, requests, active.epoch);
            return Err(PutRefused::RequestPressure);
        };
        self.invalidate_request += 1;
        let header = Header {
            principal: config.principal,
            key_epoch: ring.epoch(),
            owner_nonce,
            client_nonce,
            sequence,
            epoch: active.epoch,
            allocation: low,
            offset: high,
            ..header(Kind::Invalidate, self.invalidate_request, key)
        };
        match transmit(*crc, ring, transport, config.endpoint, &header, &[]) {
            Sent::Taken => Ok(self.invalidate_request),
            _ => Err(PutRefused::RequestPressure),
        }
    }

    /// [`invalidate`](Self::invalidate), returning beside the request field the epoch of the session that sent the frame. The session is read ahead of the call, and nothing between that read and the send changes the client's active session, so a call that returns a request field sent its frame under the epoch returned with it.
    ///
    /// # Errors
    ///
    /// As [`invalidate`](Self::invalidate).
    pub fn invalidate_under(
        &mut self,
        key: [u8; 32],
        low: u64,
        high: u64,
    ) -> Result<InvalidateSent, PutRefused> {
        let active = self.sessions.active(OWNER).ok_or(PutRefused::NoSession)?;
        let request = self.invalidate(key, low, high)?;
        let epoch = active.epoch;
        Ok(InvalidateSent { request, epoch })
    }

    /// The interval, in microseconds, at which a caller offers again a request that waited for local buffer capacity no datagram brings back: the lesser of the fetch and the upload retry interval of the client's configuration.
    pub fn capacity_interval_us(&self) -> u64 {
        self.config.fetch.retry_us.min(self.config.upload.retry_us)
    }

    /// The oldest INVALIDATED received and not yet taken. The inbox holds `INVALIDATED_INBOX` untaken acknowledgments and drops the next one to arrive.
    pub fn take_invalidated(&mut self) -> Option<Invalidated> {
        self.invalidated.pop_front()
    }

    pub fn prepare(
        &mut self,
        id: RequestId,
        metadata_len: u32,
        body_len: u32,
        ttl_ms: u32,
    ) -> Result<(), PrepareRefused> {
        self.upload
            .prepare(&mut self.requests, id, metadata_len, body_len, ttl_ms)
    }

    pub fn supply(
        &mut self,
        id: RequestId,
        index: u32,
        bytes: &[u8],
    ) -> Result<usize, SupplyRefused> {
        let Self {
            upload,
            requests,
            sessions,
            session_wires,
            ring,
            config,
            ..
        } = self;
        upload.supply_with(requests, id, index, bytes, |epoch, wire, to| {
            if !cfg!(target_arch = "aarch64") {
                return None;
            }
            let nonces = of_session(sessions, *session_wires, epoch, wire)?;
            ring.with_data_hash(OWNER, config.endpoint, nonces, |hash| {
                hash.digest_with_crc_into(bytes, to)
            })
        })
    }

    pub fn put_outcome(&self, id: RequestId) -> Option<UploadOutcome> {
        self.upload.outcome(&self.requests, id)
    }

    pub fn put_first(&self, id: RequestId) -> Option<u32> {
        self.upload.first(&self.requests, id)
    }

    #[inline]
    pub(crate) fn rest_put(&mut self, id: RequestId, tag: u32) -> bool {
        self.upload.rest(&self.requests, id, tag)
    }

    #[inline]
    pub(crate) fn drain_rested(&mut self, each: impl FnMut(u32)) {
        self.upload.drain_rested(each);
    }

    #[cfg(test)]
    pub(crate) fn put_idle(&self, id: RequestId, supplied: u32) -> bool {
        self.upload.idle(&self.requests, id, supplied)
    }

    /// Upload `id`'s fill serial, cumulative receipt base and grant.
    #[cfg(test)]
    pub(crate) fn put_receipt(&self, id: RequestId) -> Option<(u64, u32, u32)> {
        self.upload.receipt(&self.requests, id)
    }

    /// The request ID carried by upload `id`'s frames; `id` is the
    /// request-table handle.
    #[cfg(any(test, feature = "measure"))]
    pub(crate) fn put_wire(&self, id: RequestId) -> Option<u64> {
        self.requests.upload(id).map(|upload| upload.wire())
    }

    /// The request ID carried by GET `id`'s frames; `id` is the
    /// request-table handle.
    #[cfg(any(test, feature = "measure"))]
    pub(crate) fn get_wire(&self, id: RequestId) -> Option<u64> {
        self.requests.fetch(id).map(|fetch| fetch.wire())
    }

    /// `admitted` returns `Fetch::admitted` when `id` names a live GET, and zero when `id` names a retired request or a PUT.
    #[cfg(test)]
    pub(super) fn admitted(&self, id: RequestId) -> u32 {
        self.requests.fetch(id).map_or(0, |fetch| fetch.admitted())
    }

    /// RESULT frames this client's uploads have accepted.
    #[cfg(test)]
    pub(super) fn put_results(&self) -> u64 {
        self.upload.results()
    }

    pub fn sources(&self) -> &[SourceSlot<'m>] {
        self.upload.slots()
    }

    /// Admitted uploads not yet released.
    #[cfg(test)]
    pub(super) fn live_uploads(&self) -> usize {
        self.upload.live()
    }

    /// `admission_state` returns the request census and the next generation.
    #[cfg(test)]
    pub(super) fn admission_state(&self) -> (super::requests::RequestCensus, Option<u64>) {
        let census = self.requests.table().census();
        (census, self.requests.releases().next_generation())
    }

    /// Upload `id`'s whole state; see [`UploadCore::snapshot`].
    #[cfg(test)]
    pub(super) fn upload_snapshot(&self, id: RequestId) -> String {
        self.upload.snapshot(&self.requests, id)
    }

    /// Receive boxes reserved: the live requests' initial grants and the leases the application holds from closed requests.
    #[cfg(test)]
    pub(super) fn reserved(&self) -> u32 {
        self.fetch.reserved()
    }

    /// The next fragment of request `id` in order, if received.
    #[inline]
    pub fn take(&mut self, id: RequestId) -> Option<FragmentLease<'m>> {
        self.fetch.take(&mut self.requests, id)
    }

    /// Request `id`'s outcome once decided.
    pub fn outcome(&self, id: RequestId) -> Option<Outcome> {
        self.fetch.outcome(&self.requests, id)
    }

    /// GET `id`'s terminal observation once its outcome is decided.
    pub fn terminal(&self, id: RequestId) -> Option<Terminal> {
        self.fetch.terminal(&self.requests, id)
    }

    /// Whether the transport took GET `id`'s first GET frame, for a GET whose outcome is decided and which has not retired; `None` for any other request. A GET that ended before a send call took one of its GET frames reads `Some(false)`: the owner never saw it.
    pub fn first_taken(&self, id: RequestId) -> Option<bool> {
        self.fetch.first_taken(&self.requests, id)
    }

    /// The transport's first take of a GET frame for `id` records the poll's `now_us`.
    pub(crate) fn first_taken_us(&self, id: RequestId) -> Option<u64> {
        self.fetch.first_taken_us(&self.requests, id)
    }

    /// `drain_touched` calls `each` once per distinct touched slot, in ascending slot order.
    #[inline]
    pub(crate) fn drain_touched(&mut self, each: impl FnMut(u16)) {
        self.fetch.drain_touched(each);
    }

    #[cfg(test)]
    pub(crate) fn holds_next(&self, id: RequestId) -> bool {
        self.fetch.holds_next(&self.requests, id)
    }

    /// Ends request `id`. A GET ends at once, its outcome taking the time of the client's latest poll or admission, and sends its CANCEL. A PUT with a control frame in a chunk handed to a send call sends PUT CANCEL and settles on the owner's reply, or `Unknown` once retries run out; any other PUT ends `NotStarted`.
    pub fn cancel(&mut self, id: RequestId) {
        self.fetch.cancel(&mut self.requests, id);
        self.upload.cancel(&mut self.requests, id);
    }

    /// Lets [`retire`](Self::retire) release PUT `id` once its outcome is `Unknown`, returning whether it was; false for any other outcome.
    pub fn abandon(&mut self, id: RequestId) -> bool {
        self.upload.abandon(&mut self.requests, id)
    }

    /// Retires request `id`'s slot once its outcome is decided and its CANCEL, if any, was sent, returning whether it did; a PUT whose outcome is `Unknown` retires once [`abandon`](Self::abandon) accepted it, and a PUT retires once the device returned every slot it held. Leases already taken stay valid.
    #[must_use = "a false result leaves the request's slot live until a later poll sends its CANCEL, `abandon` accepts an `Unknown` PUT, or the device returns a PUT's slots"]
    pub fn retire(&mut self, id: RequestId) -> bool {
        self.fetch.close(&mut self.requests, id) || self.upload.close(&mut self.requests, id)
    }

    /// One bounded turn at `now_us`: GET deadlines, one receive batch, the shard-route check that ends the active session's requests once its route stops admitting its tenure, timers, then at most `batch` request frames staged together and handed to the transport in calls of up to 8 datagrams, ending the session's requests when its send sequence ran out, then the transport's device returns.
    ///
    /// After a waiting HELLO or CONFIRM, the poll selects its frames in this order: the GET, ACK and CANCEL frames of the requests in request-table slot order from a cursor, wrapping, then PUT control frames, then PUT DATA frames. The frames leave in that order, except that each GET frame after the poll's first GET moves up behind it, and the poll's GET frames leave as packed GETs: datagrams of up to [`MAX_PACKED_GETS`] GET frames cut from the poll's first GET frame, each frame with its own session sequence and tag. Every other frame leaves in a datagram of its own, so a poll with fewer than two GET frames sends each frame in a datagram of its own, in the order it selected them. A packed datagram needs an owner that accepts packed datagrams: every owner this client can open a session with accepts them, and an owner that does not drops the datagram whole as `Malformed`, with no reply.
    #[inline]
    pub fn poll(&mut self, now_us: u64) -> PollReport {
        self.poll_into(now_us, &mut NoDestinations)
    }

    /// `poll_into` asks `sink` for writable payload ranges for the turn's GET fragments.
    #[inline]
    pub fn poll_into(&mut self, now_us: u64, sink: &mut impl Destinations) -> PollReport {
        let mut report = PollReport::default();
        self.turn(now_us, &mut report, sink);
        report
    }

    /// The turn [`poll`](Self::poll) describes, counted into `report`. `poll` is the `#[inline]` wrapper that builds the report, so in a caller that inlines it the report lives in the caller's frame and the turn fills it there.
    fn turn(&mut self, now_us: u64, report: &mut PollReport, sink: &mut impl Destinations) {
        let decided = self.fetch.decided();
        self.fetch.begin(now_us);
        self.refused_retry_us = None;
        self.fetch.expire(&mut self.requests, now_us);
        self.receive_batch(now_us, report, sink);
        report.withheld = self.withhold_unrouted();
        self.fetch.tick(&mut self.requests, now_us);
        self.upload
            .tick(&mut self.requests, now_us, &report.accepted);
        self.bootstrap_tick(now_us);
        // A send sequence that ran out during the turn's sends deleted its session from the session table, so the session's requests end as a replaced session's do.
        if let Some(epoch) = self.send_batch(now_us, report) {
            end_requests(&mut self.fetch, &mut self.upload, &mut self.requests, epoch);
        }
        self.transport.reclaim();
        report.decided = u32::try_from(self.fetch.decided() - decided).unwrap_or(u32::MAX);
    }

    /// When the shard route stops admitting the active session's tenure, `withhold_unrouted` ends the session's GETs and uploads. It returns `true` only on the transition to `withheld = true`. While that session remains active, a later call clears `withheld` only where the session's shard is the client's declared one, or the client holds none, and the route binds that tenure again.
    fn withhold_unrouted(&mut self) -> bool {
        if self.withheld {
            self.withheld = match (self.shard, self.sessions.tenure(OWNER)) {
                // A session of another shard than the declared one stays withheld, whatever the table binds.
                (Some(shard), Some(tenure)) => {
                    !(merges(self.declared, shard) && self.routes.binds(shard, tenure))
                }
                _ => self.sessions.active(OWNER).is_some(),
            };
            return false;
        }
        // A session the route admits is active and keeps its requests.
        if self.routable() {
            return false;
        }
        if let Some(session) = self.sessions.active(OWNER) {
            end_requests(
                &mut self.fetch,
                &mut self.upload,
                &mut self.requests,
                session.epoch,
            );
            self.withheld = true;
        }
        self.withheld
    }

    fn receive_batch(
        &mut self,
        now_us: u64,
        report: &mut PollReport,
        sink: &mut impl Destinations,
    ) {
        let got = match self
            .transport
            .receive(self.receive, &mut self.scratch, &mut self.meta)
        {
            Ok(got) => got,
            Err(error) => {
                report.failed = Some(code_of(error));
                0
            }
        };
        report.received += got as u32;
        // An empty receive hands the inbox nothing.
        if got == 0 {
            return;
        }
        let Self {
            config,
            crc,
            ring,
            sessions,
            requests,
            fetch,
            upload,
            scratch,
            meta,
            state,
            bootstrap,
            bootstrap_due_us,
            bootstrap_sent,
            invalidated,
            routes,
            declared,
            shard,
            route_slot,
            withheld,
            session_wires,
            ..
        } = self;
        let mut inbox = Inbox {
            endpoint: config.endpoint,
            crc: *crc,
            ring,
            sessions,
            requests,
            fetch,
            upload,
            state,
            bootstrap,
            bootstrap_due_us,
            bootstrap_sent,
            invalidated,
            routes: routes.as_ref(),
            declared: *declared,
            shard,
            route_slot,
            withheld,
            session_wires,
            unrouted: 0,
            holders: 0,
            other_version: None,
        };
        // Datagrams go two at a time, their tags verified together; a datagram without a parsed partner is verified alone.
        let got = got.min(scratch.len());
        let mut at = 0;
        while at < got {
            let Some(lease) = scratch[at].take() else {
                at += 1;
                continue;
            };
            let first_meta = meta[at];
            at += 1;
            let Some(first) = inbox.parsed(&lease, first_meta) else {
                report.dropped += 1;
                continue;
            };
            let aim = inbox.aim(&first);
            let partner = (at < got)
                .then(|| scratch[at].take())
                .flatten()
                .map(|lease| (lease, meta[at]));
            let Some((other, other_meta)) = partner else {
                let accepted = match inbox.alone(&first, lent(sink, aim)) {
                    Some(frame) if !frame.copied() => {
                        let taken = inbox.dispatch(&frame, aim, now_us);
                        inbox.finish(taken, frame.header(), lease, now_us)
                    }
                    Some(frame) => {
                        let taken = inbox.dispatch(&frame, aim, now_us);
                        inbox.finish_copied(taken, frame.header(), lease, (aim, sink), now_us)
                    }
                    None => refused(aim, sink),
                };
                report.accepted += u32::from(accepted);
                report.dropped += u32::from(!accepted);
                continue;
            };
            at += 1;
            let second = inbox.parsed(&other, other_meta);
            let beside = second.as_ref().and_then(|second| inbox.aim(second));
            let shared = aim.is_some_and(|aim| beside.is_some_and(|beside| aim.shares(&beside)));
            let Some(second) = second.filter(|_| !shared) else {
                if shared {
                    at -= 1;
                    scratch[at] = Some(other);
                } else {
                    report.dropped += 1;
                }
                let accepted = match inbox.alone(&first, lent(sink, aim)) {
                    Some(frame) if !frame.copied() => {
                        let taken = inbox.dispatch(&frame, aim, now_us);
                        inbox.finish(taken, frame.header(), lease, now_us)
                    }
                    Some(frame) => {
                        let taken = inbox.dispatch(&frame, aim, now_us);
                        inbox.finish_copied(taken, frame.header(), lease, (aim, sink), now_us)
                    }
                    None => refused(aim, sink),
                };
                report.accepted += u32::from(accepted);
                report.dropped += u32::from(!accepted);
                continue;
            };
            let (verified_first, verified_second) = inbox.ring.authenticate_pair_into(
                (&first, OWNER),
                (&second, OWNER),
                inbox.endpoint,
                Direction::OwnerToClient,
                &mut Lent {
                    sink: &mut *sink,
                    aims: [aim, beside],
                },
            );
            let accepted = match verified_first {
                Ok(frame) if !frame.copied() => {
                    let taken = inbox.dispatch(&frame, aim, now_us);
                    inbox.finish(taken, frame.header(), lease, now_us)
                }
                Ok(frame) => {
                    let taken = inbox.dispatch(&frame, aim, now_us);
                    inbox.finish_copied(taken, frame.header(), lease, (aim, sink), now_us)
                }
                Err(_) => refused(aim, sink),
            };
            report.accepted += u32::from(accepted);
            report.dropped += u32::from(!accepted);
            let accepted = match verified_second {
                Ok(frame) if !frame.copied() => {
                    let taken = inbox.dispatch(&frame, beside, now_us);
                    inbox.finish(taken, frame.header(), other, now_us)
                }
                Ok(frame) => {
                    let taken = inbox.dispatch(&frame, beside, now_us);
                    inbox.finish_copied(taken, frame.header(), other, (beside, sink), now_us)
                }
                Err(_) => refused(beside, sink),
            };
            report.accepted += u32::from(accepted);
            report.dropped += u32::from(!accepted);
        }
        report.unrouted += inbox.unrouted;
        report.holders += inbox.holders;
        report.accepted -= inbox.holders;
        if let Some(found) = inbox.other_version {
            report.other_version = Some(OtherVersion {
                found,
                spoken: VERSION,
            });
        }
    }

    /// Resends the bootstrap frame of an opening that went unanswered, or fails the opening once its resends are spent. The resend is the pending handshake's CONFIRM while [`Sessions::confirm`] grants a repeat, and a fresh HELLO otherwise.
    fn bootstrap_tick(&mut self, now_us: u64) {
        if self.state != SessionState::Opening
            || self.bootstrap.is_some()
            || now_us < self.bootstrap_due_us
        {
            return;
        }
        if self.bootstrap_sent > u64::from(self.config.bootstrap_attempts) {
            self.state = SessionState::Failed;
            return;
        }
        let resend = match self.sessions.confirm(OWNER) {
            Ok(confirm) => Ok(confirm),
            Err(_) => self.sessions.hello(OWNER),
        };
        match resend {
            Ok(frame) => self.bootstrap = Some(frame),
            Err(_) => self.state = SessionState::Failed,
        }
    }

    /// Stages, seals and sends the turn's frames. Returns the epoch of the active session when its send sequence ran out under a frame being staged: the session table deleted that session, and the frame went unsent and counts in `report.dropped`.
    fn send_batch(&mut self, now_us: u64, report: &mut PollReport) -> Option<u64> {
        // Every frame the turn stages is the waiting bootstrap frame or the frame of a marked fetch or upload slot, so a turn with none of them returns before staging.
        if self.bootstrap.is_none() && !self.fetch.marked() && !self.upload.may_send() {
            return None;
        }
        let budget = self.meta.len();
        let Self {
            requests,
            fetch,
            upload,
            sessions,
            ring,
            config,
            transport,
            crc,
            refused_retry_us,
            recovery_due,
            bootstrap,
            bootstrap_sent,
            bootstrap_due_us,
            frames,
            header_tags,
            asked,
            staged,
            lone_send_to_upload,
            session_wires,
            ..
        } = self;
        let bootstrap_sent_now = bootstrap.is_some();
        *recovery_due = false;
        if let Some(step) = *bootstrap {
            let header = Header {
                principal: config.principal,
                key_epoch: ring.epoch(),
                owner_nonce: step.owner_nonce,
                client_nonce: step.client_nonce,
                sequence: step.sequence,
                epoch: step.epoch,
                datagram_len: step.caps.body().len() as u32,
                ..header(step.kind, 0, [0; 32])
            };
            let sent = transmit(
                *crc,
                ring,
                transport,
                config.endpoint,
                &header,
                &step.caps.body(),
            );
            sent.record(report);
            if sent == Sent::Blocked {
                *refused_retry_us = Some(now_us.saturating_add(config.bootstrap_retry_us));
                return None;
            }
            // A frame the transport failed counts as one sent and lost, so a failing transport spends the resends too.
            *bootstrap = None;
            *bootstrap_sent += 1;
            *bootstrap_due_us = now_us.saturating_add(config.bootstrap_retry_us);
            // A call refused as recovery due is the last call of its pass, whichever frame it carried: the request frames are not staged, so each stays due as it stands, and no clock is armed.
            if sent == Sent::Refused {
                *recovery_due = true;
                return None;
            }
        }
        // A bootstrap send, taken or failed, uses one of the turn's sends.
        let remaining = budget - usize::from(bootstrap_sent_now);
        // Only the active session's frames pass `of_session` and reach `next_sequence`, so a refusal there is that session's spent sequence.
        let mut spent = None;
        asked.clear();
        // One send stays with the upload core while it may have a control frame or a fragment due, so GET frames due every poll leave PUT control and DATA frames their turn; a lone send both cores may claim goes to each in turn.
        let reserve = upload.may_send() && (remaining > 1 || *lone_send_to_upload);
        if remaining == 1 && upload.may_send() && fetch.marked() {
            *lone_send_to_upload = !*lone_send_to_upload;
        }
        let fetch_budget = remaining.saturating_sub(usize::from(reserve));
        // The fetch core hands out the poll's GET frames with no other frame between them, and an ACK or CANCEL it
        // selects after the first GET behind the last GET. Each frame is staged and takes its sequence as it is
        // handed out, so on the wire the GET frames form one block, `block`, at the first GET's position, and
        // sequences rise in wire order.
        let mut block = 0..0;
        if fetch.marked() {
            let mut get_staged = false;
            fetch.poll(
                requests,
                now_us,
                fetch_budget,
                #[inline(always)]
                |ask| {
                    let live = of_session(sessions, *session_wires, ask.epoch, ask.header.request);
                    // A frame whose session ended goes unsent; its request ended with it.
                    let Some((owner_nonce, client_nonce)) = live else {
                        report.dropped += 1;
                        return true;
                    };
                    // A frame whose send sequence ran out goes unsent; the poll ends its session's requests after the sends.
                    let Ok(sequence) = sessions.next_sequence(OWNER) else {
                        report.dropped += 1;
                        spent = Some(ask.epoch);
                        return true;
                    };
                    let header = Header {
                        principal: config.principal,
                        key_epoch: ring.epoch(),
                        owner_nonce,
                        client_nonce,
                        sequence,
                        epoch: ask.epoch,
                        ..ask.header
                    };
                    // The fetch core hands out at most `fetch_budget` frames, so a box is left for each.
                    let Some(encoded) = frames.get_mut(asked.len()) else {
                        return false;
                    };
                    if encode(*crc, &header, [&[], &[]], encoded).is_ok() {
                        if ask.header.kind == Kind::Get {
                            // The fetch core hands out a poll's GET frames with no other frame between them, so each staged GET extends the block by one frame.
                            if !get_staged {
                                get_staged = true;
                                block = asked.len()..asked.len();
                            }
                            debug_assert_eq!(block.end, asked.len());
                            block.end += 1;
                        }
                        asked.push(Asked::from(&ask));
                    } else {
                        Sent::Failed(None).record(report);
                    }
                    true
                },
            );
        }
        staged.clear();
        // `frames` holds, in wire order: the fetch frames handed out ahead of the first GET, the GET block at `block`,
        // the ACK and CANCEL frames handed out behind it up to `fetched`, then the PUT control frames up to `data`
        // and the PUT DATA frames up to `total`.
        let fetched = asked.len();
        upload.poll(requests, now_us, remaining - fetched, |epoch, ask| {
            let live = of_session(sessions, *session_wires, epoch, ask.request);
            // A frame whose session ended, or whose send sequence ran out, goes unsent; its upload ends with it.
            let (Some((owner_nonce, client_nonce)), Some(encoded)) =
                (live, frames.get_mut(fetched + staged.len()))
            else {
                report.dropped += 1;
                return false;
            };
            let Ok(sequence) = sessions.next_sequence(OWNER) else {
                report.dropped += 1;
                spent = Some(epoch);
                return false;
            };
            let header = Header {
                principal: config.principal,
                key_epoch: ring.epoch(),
                owner_nonce,
                client_nonce,
                sequence,
                epoch,
                ..ask
            };
            if encode(*crc, &header, [&[], &[]], encoded).is_ok() {
                staged.push((OWNER, ask.request, None));
            } else {
                Sent::Failed(None).record(report);
            }
            true
        });
        let headers = fetched + staged.len();
        let tagged = seal_headers(ring, config.endpoint, &mut frames[..headers]);
        if tagged < headers {
            Sent::Failed(None).record(report);
            asked.truncate(tagged);
            staged.truncate(tagged.saturating_sub(fetched));
            block.end = block.end.min(tagged);
        }
        let fetched = asked.len();
        let room = remaining - fetched - staged.len();
        let polled = staged.len();
        upload.data(requests, room, |epoch, ask, slot, source| {
            let live = of_session(sessions, *session_wires, epoch, ask.request);
            // A DATA frame whose session ended, or whose send sequence ran out, goes unsent; its upload ends with it.
            let (Some((owner_nonce, client_nonce)), Some(encoded)) =
                (live, frames.get_mut(fetched + staged.len()))
            else {
                report.dropped += 1;
                return false;
            };
            let Ok(sequence) = sessions.next_sequence(OWNER) else {
                report.dropped += 1;
                spent = Some(epoch);
                return false;
            };
            let header = Header {
                principal: config.principal,
                key_epoch: ring.epoch(),
                owner_nonce,
                client_nonce,
                sequence,
                epoch,
                ..ask
            };
            // The tag comes once the turn's DATA frames are encoded, so their hash chains run together.
            if encode_with_body_crc(*crc, &header, [source.bytes(), &[]], source.crc(), encoded)
                .is_ok()
            {
                staged.push((OWNER, ask.request, Some(slot)));
            } else {
                Sent::Failed(None).record(report);
            }
            true
        });
        let data = fetched + polled;
        let sealed = seal_data(
            ring,
            config.endpoint,
            &mut frames[data..fetched + staged.len()],
            (&staged[polled..], upload.slots()),
        );
        // The header tag covers the data tag embedded in the sealed header.
        let tagged = ring.header_tags(
            OWNER,
            config.endpoint,
            &frames[data..data + sealed],
            &mut header_tags[data..data + sealed],
        );
        let sealed = if tagged.is_some() { sealed } else { 0 };
        // Unsealed frames are PUT DATA, so their upload's retry sets the wake.
        if polled + sealed < staged.len() {
            Sent::Failed(None).record(report);
            *refused_retry_us = Some(now_us.saturating_add(config.upload.retry_us));
        }
        // Only the sealed prefix goes to the transport; every staged frame past the ones it took or lost stays due.
        let total = data + sealed;
        // Where the datagram that starts at the poll's first frame ends: the GET block when it starts there.
        let first = if block.contains(&0) {
            block.end.min(MAX_PACKED_GETS)
        } else {
            1
        };
        let (done, reached, lost) = if total == 0 {
            (0, 0, 0)
        } else if first == total && fetched == total {
            // One fetch datagram holds the whole poll: a lone GET, ACK or CANCEL, or one GET block of at most
            // `MAX_PACKED_GETS` frames. `send_batch` sends it inline in one transport call; `send_staged` is an
            // out-of-line call that serves every other poll. `send_batch` and `send_staged` handle the result of a
            // one-datagram transport call the same way.
            match send_one(transport, &frames[..total], None) {
                Ok(0) => {
                    Sent::Blocked.record(report);
                    (0, total, 0)
                }
                Ok(_) => {
                    report.sent += 1;
                    if !block.is_empty() {
                        fetch.taken(requests, &asked[..total], now_us);
                    }
                    (total, total, total)
                }
                Err(error) => {
                    Sent::Failed(code_of(error)).record(report);
                    *recovery_due |= error == DatagramError::RecoveryDue;
                    (total, total, 0)
                }
            }
        } else {
            send_staged(
                transport,
                (&frames[..total], &header_tags[..total]),
                block,
                (&staged[..polled + sealed], upload.slots()),
                (report, recovery_due),
                |taken| fetch.taken(requests, &asked[taken], now_us),
            )
        };
        if done < total {
            // A call that took nothing with no error arms the retry clock for the frames it left. A pass that ended at a call refused as recovery due arms none: the frames that no call carried were refused by nobody, and the reclaim behind the pass runs the recovery, so they are due at once.
            if !*recovery_due {
                // Fetch frames fill `frames[..fetched]` and PUT frames the rest, so the refused range names which retry intervals apply.
                let retry_us = match (done < fetched, total > fetched) {
                    (true, true) => config.fetch.retry_us.min(config.upload.retry_us),
                    (true, false) => config.fetch.retry_us,
                    (false, _) => config.upload.retry_us,
                };
                *refused_retry_us = Some(now_us.saturating_add(retry_us));
            }
            // The frames from `done` on stay due for the next sending poll: those that a call which took nothing with no error left, and those that no call carried behind a call refused as recovery due. A frame of a call so refused counts in `done` and is not among them.
            for frame in &asked[done.min(fetched)..] {
                fetch.unsend(requests, *frame);
            }
        }
        for (at, (peer, wire, slot)) in staged.iter().enumerate() {
            let at = fetched + at;
            match slot {
                Some(slot) if at >= done => upload.unsent(requests, *slot),
                Some(_) => {}
                None if (lost..done).contains(&at) => upload.lost(requests, (*peer, *wire)),
                None => upload.handed(requests, (*peer, *wire), at < reached, at < done),
            }
        }
        spent
    }

    /// Cancels every undecided request, discards any pending HELLO or CONFIRM, and sends the CANCELs in turns of at most `batch` until every one went out or the transport refuses a send, then closes and returns the report of those sends, where `blocked` means CANCELs stayed unsent, with the transport, whose device the caller stops. A pass offers what is due behind the cancels: the CANCEL of each request that the close or an earlier call ended, the CANCEL or PUT CANCEL of a request that the client gave up earlier while its owner may still hold it, and the final ACK of each completed request whose ACK still waited. Of each frame the report tells one of three things: the transport took it, which counts in `sent`; a call carried it and lost it, which shows in `failed`; or no call took it, so it stays unsent. A send call that the transport refuses as recovery due ([`DatagramError::RecoveryDue`]) is such a refusal: the close ends at it, each frame that the call carried is lost, the report holds the input-output error number in `failed`, and `blocked` is set beside it where a CANCEL or a PUT CANCEL is left that no call carried; a final ACK that is left sets it nowhere. Leases already taken stay valid until dropped. The close consumes the client with the fetch report its cancels update, so callers read [`fetch_report`](Self::fetch_report) before the call.
    #[must_use = "the report's `blocked` says whether every CANCEL went out"]
    pub fn close(mut self, now_us: u64) -> (PollReport, D) {
        self.fetch.cancel_all(&mut self.requests);
        self.upload.close_all(&mut self.requests);
        self.requests.ripen(u64::MAX);
        self.bootstrap = None;
        // Only a refusal during this close stops the drain; an earlier poll's refusal has no bearing on it.
        self.refused_retry_us = None;
        self.recovery_due = false;
        let mut report = PollReport::default();
        while self.fetch.due(&self.requests)
            && self.refused_retry_us.is_none()
            && !self.recovery_due
        {
            self.send_batch(now_us, &mut report);
        }
        // A call refused as recovery due shows in `failed`, and it ended the drain: a CANCEL or a PUT CANCEL that no call carried stays unsent, which `blocked` tells beside the failure. A final ACK that is left is no CANCEL.
        report.blocked |= self.recovery_due && self.fetch.cancel_due(&self.requests);
        (report, self.transport)
    }
}

#[cfg(test)]
impl<D> Client<'_, D> {
    pub(super) fn sessions_mut(&mut self) -> &mut Sessions {
        &mut self.sessions
    }

    pub(super) fn reread(&mut self, read: fn(u16) -> u16) {
        self.upload.reread(read);
    }

    pub(super) fn change_source(&mut self, slot: usize, at: usize) {
        self.upload.slots_mut()[slot].change(at);
    }
}

impl<D> Client<'_, D> {
    /// The transport, for its counters and device state.
    pub fn transport(&self) -> &D {
        &self.transport
    }

    /// Frames refused below the replay window of the session they name, over the client's life.
    pub(super) fn stale(&self) -> u64 {
        self.sessions.report().stale
    }

    /// The fetch core's counters over the client's life.
    pub fn fetch_report(&self) -> FetchReport {
        self.fetch.report()
    }

    /// The session as it stands: the state, the count of activating READYs, and the active session's owner boot nonce with the shard and the tenure its READY declared. The count and the active session's values come from what the READY handler stored at its one decode of that READY, and `state` is the engine's state at this call; the read changes nothing.
    pub fn observe(&self) -> SessionObserved {
        let active = (self.sessions.nonces(OWNER))
            .zip(self.sessions.tenure(OWNER))
            .zip(self.shard)
            .map(|(((owner_nonce, _), tenure), shard)| ActiveSession {
                owner_nonce,
                shard,
                tenure,
            });
        SessionObserved {
            state: self.state,
            activations: self.sessions.report().activations,
            active,
        }
    }

    /// GETs refused at admission over the client's life, one count per refused call, by cause. A refused GET
    /// receives no attempt identity, so it has no outcome or terminal observation.
    pub fn refusals(&self) -> AdmissionRefusals {
        self.refused
    }

    /// The earliest time the client has timer work: 0 while a frame is due and no retry clock of a refused send stands, one retry interval after a send call that took nothing with no error, or `None` when only arriving datagrams can give it work. A pass that ended at a call refused as recovery due ([`DatagramError::RecoveryDue`]) arms no clock, so a client with a frame due behind it names 0: the reclaim behind the pass runs the transport's recovery, and a transport that puts its recovery off is polled without a wait until it runs, each such poll losing every frame that its refused call carried, one at least. That holds for every pass that sealed what it staged: a pass whose PUT DATA frames failed to seal set one upload retry out ahead of its calls, and that clock stands whatever the transport answered.
    /// Read it after releasing leases, since a release can make a grant due.
    pub fn next_deadline_us(&self) -> Option<u64> {
        let wake = self.fetch.wake(&self.requests);
        let (uploads_due, uploads_at) = self.upload.wake(&self.requests);
        let due = wake.due || uploads_due || self.bootstrap.is_some();
        let bootstrap = (self.state == SessionState::Opening && self.bootstrap.is_none())
            .then_some(self.bootstrap_due_us);
        let timers = wake
            .deadline_us
            .into_iter()
            .chain(uploads_at)
            .chain(bootstrap)
            .chain(self.refused_retry_us)
            .min();
        if due && self.refused_retry_us.is_none() {
            Some(0)
        } else {
            timers
        }
    }
}

/// [`Client::poll_into`] writes to a GET fragment's destination range before verifying the frame's tag and zeroes the range if it drops the frame. Read the range only when the fragment's lease reports [`FragmentLease::copied`].
pub trait Destinations {
    /// `destination` returns `len` writable bytes at payload `offset` for GET `request`. Returning `None` keeps the fragment in its datagram.
    fn destination(&mut self, request: RequestId, offset: u64, len: usize) -> Option<&mut [u8]>;
}

/// `NoDestinations` keeps every fragment in its datagram.
pub struct NoDestinations;

impl Destinations for NoDestinations {
    #[inline(always)]
    fn destination(&mut self, _request: RequestId, _offset: u64, _len: usize) -> Option<&mut [u8]> {
        None
    }
}

#[derive(Clone, Copy)]
struct Aim {
    request: RequestId,
    offset: u64,
    len: usize,
}

impl Aim {
    fn shares(&self, other: &Self) -> bool {
        (self.request, self.offset) == (other.request, other.offset)
    }
}

struct Lent<'s, S> {
    sink: &'s mut S,
    aims: [Option<Aim>; 2],
}

impl<S: Destinations> BodyTargets for Lent<'_, S> {
    #[inline(always)]
    fn target(&mut self, at: usize) -> Option<&mut [u8]> {
        lent(self.sink, self.aims[at])
    }
}

#[inline(always)]
fn lent(sink: &mut impl Destinations, aim: Option<Aim>) -> Option<&mut [u8]> {
    match aim {
        Some(aim) => range(sink, aim),
        None => None,
    }
}

#[inline(never)]
fn range(sink: &mut impl Destinations, aim: Aim) -> Option<&mut [u8]> {
    sink.destination(aim.request, aim.offset, aim.len)
}

#[cold]
#[inline(never)]
fn clear(aim: Option<Aim>, sink: &mut impl Destinations) {
    if let Some(to) = lent(sink, aim) {
        to.fill(0);
    }
}

#[inline(always)]
fn refused(aim: Option<Aim>, sink: &mut impl Destinations) -> bool {
    if aim.is_some() {
        clear(aim, sink);
    }
    false
}

/// The client's receive side for one batch: the parts of the endpoint a received datagram reaches.
struct Inbox<'c, 'm> {
    endpoint: u32,
    crc: Crc32c,
    ring: &'c KeyRing,
    sessions: &'c mut Sessions,
    requests: &'c mut ClientRequests<'m>,
    fetch: &'c mut FetchCore<'m>,
    upload: &'c mut UploadCore<'m>,
    state: &'c mut SessionState,
    bootstrap: &'c mut Option<Bootstrap>,
    bootstrap_due_us: &'c mut u64,
    bootstrap_sent: &'c mut u64,
    invalidated: &'c mut VecDeque<Invalidated>,
    routes: &'c ShardRoutes,
    /// The client's declared shard, as [`Client::declare`] set it.
    declared: Option<Shard>,
    shard: &'c mut Option<Shard>,
    route_slot: &'c mut Option<usize>,
    withheld: &'c mut bool,
    session_wires: &'c mut u64,
    unrouted: u32,
    holders: u32,
    other_version: Option<u16>,
}

impl<'m> Inbox<'_, 'm> {
    /// The datagram parsed, when it came from the owner and parses.
    fn parsed<'b>(&mut self, lease: &'b PacketLease<'m>, meta: Received) -> Option<Frame<'b>> {
        if meta.peer != Some(OWNER) {
            return None;
        }
        match parse(self.crc, lease.bytes(), meta.truncated) {
            Ok(frame) => Some(frame),
            Err(FrameError::Version { found }) => {
                self.other_version = Some(found);
                None
            }
            Err(_) => None,
        }
    }

    /// One parsed datagram authenticated alone; `None` for a frame that failed to authenticate. The caller dispatches and completes it as it does each frame of a verified pair, decoding the header `finish` takes from the authenticated frame at the call site.
    fn alone<'f, 'b>(
        &self,
        frame: &'f Frame<'b>,
        to: Option<&mut [u8]>,
    ) -> Option<Authenticated<'f, 'b>> {
        self.ring
            .authenticate_with_crc(frame, OWNER, self.endpoint, Direction::OwnerToClient, to)
            .ok()
    }

    #[inline(always)]
    fn aim(&self, frame: &Frame<'_>) -> Option<Aim> {
        if frame.kind() != Kind::Data || frame.raw_body().is_empty() {
            return None;
        }
        self.aimed(frame)
    }

    #[inline(never)]
    fn aimed(&self, frame: &Frame<'_>) -> Option<Aim> {
        let header = frame.header();
        let (request, offset) = self.fetch.destined(self.requests, OWNER, &header)?;
        Some(Aim {
            request,
            offset,
            len: frame.raw_body().len(),
        })
    }

    /// Completes a dispatched datagram, handing an admitted DATA frame's lease to the fetch core under its session, and returns whether the datagram was accepted.
    fn finish(
        &mut self,
        taken: Taken,
        header: Header,
        lease: PacketLease<'m>,
        now_us: u64,
    ) -> bool {
        match taken {
            Taken::Dropped => false,
            Taken::Accepted => true,
            Taken::Data(session, wanted) => {
                self.fetch
                    .data(self.requests, session, &header, wanted, lease, now_us);
                true
            }
        }
    }

    #[inline(never)]
    fn finish_copied(
        &mut self,
        taken: Taken,
        header: Header,
        lease: PacketLease<'m>,
        (aim, sink): (Option<Aim>, &mut impl Destinations),
        now_us: u64,
    ) -> bool {
        let (accepted, held) = match taken {
            Taken::Dropped => (false, false),
            Taken::Accepted => return true,
            Taken::Data(session, wanted) => {
                let held = self.fetch.hold_data(
                    self.requests,
                    session,
                    &header,
                    wanted,
                    (lease, true),
                    now_us,
                );
                (true, held)
            }
        };
        if !held {
            clear(aim, sink);
        }
        accepted
    }

    /// Whether the shard route admits a response on the active session, checked for each frame before the fetch or
    /// upload core reads it, the frame carrying a response's last byte included. A session raises its
    /// shard's high-water to its bound tenure and is admitted only while the route is Bound to exactly that tenure, and
    /// a withheld session is refused without the table's lock. A refused frame is dropped, and the poll's
    /// [`withhold_unrouted`](Client::withhold_unrouted) then ends the session's GETs and uploads. A session without a
    /// READY-bound shard and tenure is refused.
    fn routed(&mut self) -> bool {
        #[cfg(test)]
        if NO_ROUTE_CHECK.with(std::cell::Cell::get) {
            return true;
        }
        let admitted = match (*self.shard, self.sessions.tenure(OWNER)) {
            (Some(shard), Some(tenure)) => {
                !*self.withheld && self.routes.admit(shard, tenure, || self.binder())
            }
            _ => false,
        };
        if !admitted {
            self.unrouted += 1;
        }
        admitted
    }

    /// The active session as the shard routes name it: this client's boot nonce and the session's epoch.
    fn binder(&self) -> Option<Binder> {
        let (_, client_nonce) = self.sessions.nonces(OWNER)?;
        Binder::new(client_nonce, self.sessions.active(OWNER)?.epoch)
    }

    /// Admits `frame` to the active session when its sequence is above every sequence that session admitted, and
    /// reports whether it did; such a frame may withdraw a binding (`ShardRoutes::reply`).
    fn admit_newest(&mut self, frame: &Authenticated<'_, '_>) -> bool {
        #[cfg(test)]
        if UNORDERED_WITHDRAWALS.get() {
            return self.sessions.active(OWNER).is_some();
        }
        self.sessions.admit_newest(frame)
    }

    /// Admits a response frame through the session table and then the shard route.
    fn admit_response(&mut self, frame: &Authenticated<'_, '_>) -> Option<Admitted> {
        let session = self.sessions.admit(frame).ok()?;
        self.routed().then_some(session)
    }

    /// Hands one authenticated datagram to the session table, the shard route and the fetch or upload core, or merges an ownership frame into the shard routes, where the session table decides only whether a WrongOwner may withdraw a binding. THE DECLARED SHARD ALONE: where the client holds a declared shard, a READY of another shard activates its session, withheld, and reaches no route, and an ownership frame of another shard is dropped and counted unrouted ([`Client::declare`]); an admitted DATA frame comes back for its lease once its body crc passed, when the fetch core wants it.
    fn dispatch(&mut self, frame: &Authenticated<'_, '_>, aim: Option<Aim>, now_us: u64) -> Taken {
        let header = frame.header();
        match header.kind {
            Kind::Challenge => match self.sessions.on_challenge(frame) {
                Ok(confirm) => {
                    // A CHALLENGE answering a HELLO whose resends were spent reopens the handshake, so its CONFIRM gets resends and a deadline.
                    *self.state = SessionState::Opening;
                    *self.bootstrap = Some(confirm);
                    *self.bootstrap_due_us = now_us;
                    *self.bootstrap_sent = 0;
                    Taken::Accepted
                }
                Err(_) => Taken::Dropped,
            },
            Kind::Ready => {
                let had_active = self.sessions.active(OWNER).is_some();
                match self.sessions.on_ready(frame) {
                    Ok((_, None, _)) if had_active => Taken::Accepted,
                    Ok((session, replaced, ready)) => {
                        self.upload.owner_takes(session, &frame.header());
                        *self.state = SessionState::Active;
                        *self.bootstrap = None;
                        // THE DECLARED SHARD ALONE: a READY of another shard than the declared one is accepted, and its shard is kept for the observer, but it reaches no route and takes no place of the table, and its session is withheld from here on, which `routed` and `routable` read.
                        let merged = merges(self.declared, ready.shard);
                        if merged {
                            self.routes.ready(ready.shard, ready.tenure, self.binder());
                        }
                        *self.shard = Some(ready.shard);
                        // `ready` gives the shard its route and slot while the table has room, so the index is read after it.
                        *self.route_slot = if merged {
                            self.routes.slot(ready.shard)
                        } else {
                            None
                        };
                        *self.withheld = !merged;
                        // No request is admitted under the fresh session yet; a board past its last generation admits none.
                        *self.session_wires = self
                            .requests
                            .releases()
                            .next_generation()
                            .unwrap_or(u64::MAX);
                        if let Some(replaced) = replaced {
                            end_requests(self.fetch, self.upload, self.requests, replaced.epoch);
                        }
                        Taken::Accepted
                    }
                    Err(_) => Taken::Dropped,
                }
            }
            Kind::Data | Kind::Error | Kind::Parked => {
                let Some(session) = self.admit_response(frame) else {
                    return Taken::Dropped;
                };
                match header.kind {
                    Kind::Data => {
                        let wanted = match aim {
                            Some(aim) => Some(aim.request.into()),
                            None => self.fetch.wants(self.requests, session, &header),
                        };
                        if wanted.is_some() && frame.check_body(self.crc).is_err() {
                            return Taken::Dropped;
                        }
                        return Taken::Data(session, wanted);
                    }
                    Kind::Parked => self.fetch.parked(self.requests, session, &header),
                    _ => self.fetch.error(self.requests, session, &header),
                }
                Taken::Accepted
            }
            Kind::PutAuthority
            | Kind::PutReady
            | Kind::PutAck
            | Kind::PutResult
            | Kind::PutError => match self.admit_response(frame) {
                Some(session) if self.upload.receive(self.requests, session, &header, now_us) => {
                    Taken::Accepted
                }
                _ => Taken::Dropped,
            },
            Kind::Invalidated => match self.admit_response(frame) {
                Some(_) => received_invalidated(self.invalidated, &header),
                None => Taken::Dropped,
            },
            Kind::Holder | Kind::WrongOwner | Kind::Heartbeat | Kind::ProbeReply => {
                let Ok(body) = OwnershipBody::decode(header.kind, frame.frame().raw_body()) else {
                    return Taken::Dropped;
                };
                // THE DECLARED SHARD ALONE: a frame of another shard reaches no route and no session, and counts as the frame of a shard the full table does not hold does.
                if !merges(self.declared, body.shard) {
                    self.unrouted += 1;
                    return Taken::Dropped;
                }
                let bound = self
                    .sessions
                    .tenure(OWNER)
                    .filter(|_| *self.shard == Some(body.shard));
                // A WrongOwner answers a PROBE of the session it names; the other ownership kinds name no session.
                let newest =
                    header.kind == Kind::WrongOwner && bound.is_some() && self.admit_newest(frame);
                let receiver = match (bound, self.binder()) {
                    (Some(tenure), Some(binder)) if newest => Receiver::Newest(tenure, binder),
                    (Some(tenure), _) => Receiver::Bound(tenure),
                    (None, _) => Receiver::Unbound,
                };
                if self.routes.reply(&body, receiver).is_some() {
                    self.holders += u32::from(header.kind == Kind::Holder);
                    Taken::Accepted
                } else {
                    self.unrouted += 1;
                    Taken::Dropped
                }
            }
            Kind::Hello
            | Kind::Confirm
            | Kind::Get
            | Kind::Ack
            | Kind::Cancel
            | Kind::PutBegin
            | Kind::PutPrepare
            | Kind::PutData
            | Kind::PutCancel
            | Kind::WhoHolds
            | Kind::Probe
            | Kind::Invalidate => Taken::Dropped,
        }
    }
}

pub(super) type Staged = (PeerId, u64, Option<u16>);

/// Whether a client whose declared shard is `declared` hands the shard routes a frame of `shard`: it holds no declared shard, or `shard` is the one it holds ([`Client::declare`]).
#[inline]
fn merges(declared: Option<Shard>, shard: Shard) -> bool {
    declared.is_none_or(|declared| declared == shard)
}

/// The active session's boot nonces when the frame of epoch `epoch` and wire ID `wire` belongs to it: the epoch matches and the wire generation is at or above `session_wires`, the active session's first.
fn of_session(
    sessions: &Sessions,
    session_wires: u64,
    epoch: u64,
    wire: u64,
) -> Option<([u8; 16], [u8; 16])> {
    sessions
        .active(OWNER)
        .zip(sessions.nonces(OWNER))
        .filter(|(active, _)| {
            active.epoch == epoch && RequestId::from_wire(wire).generation() >= session_wires
        })
        .map(|(_, nonces)| nonces)
}

/// Ends session `epoch`'s undecided GETs with `SessionMismatch` and no CANCEL, then decides its uploads `Unknown`, or
/// `NotStarted` when no frame of the upload was sent.
fn end_requests<'m>(
    fetch: &mut FetchCore<'m>,
    upload: &mut UploadCore<'m>,
    requests: &mut ClientRequests<'m>,
    epoch: u64,
) {
    fetch.end_session(requests, epoch, Status::SessionMismatch);
    upload.end_session(requests, epoch);
}

/// What the session table, the shard route and the fetch or upload core made of an authenticated datagram.
enum Taken {
    Dropped,
    Accepted,
    /// An admitted DATA frame, its body crc verified when the fetch core wants it; the fetch core takes its lease under this session and the request `wants` routed it to.
    Data(Admitted, Option<Wanted>),
}

/// The error number a transport failure carries, if any. A send that met a transport whose recovery is due reads as the input-output error the client's callers count for it.
fn code_of(error: DatagramError) -> Option<i32> {
    match error {
        DatagramError::Failed { code } => code,
        DatagramError::Closed => None,
        DatagramError::RecoveryDue => Some(libc::EIO),
    }
}

/// Encodes `header` with `body` into `encoded` and tags it under the owner's key for `endpoint`, returning whether both succeeded.
fn seal_frame(
    crc: Crc32c,
    ring: &KeyRing,
    endpoint: u32,
    header: &Header,
    body: &[u8],
    encoded: &mut [u8; HEADER_LEN],
) -> bool {
    if encode(crc, header, [body, &[]], encoded).is_err() {
        return false;
    }
    tag_frame(ring, endpoint, body, encoded)
}

fn tag_frame(ring: &KeyRing, endpoint: u32, body: &[u8], encoded: &mut [u8; HEADER_LEN]) -> bool {
    let Some(tag) = mac_input_for(encoded, [body, &[]], endpoint, Direction::ClientToOwner)
        .and_then(|input| ring.tag(OWNER, &input))
    else {
        return false;
    };
    seal(encoded, tag);
    true
}

/// Tags each encoded DATA frame of `frames` with the bytes of its slot in `slots`, up to sixteen frames to one [`KeyRing::tags`] call, and returns the count of frames tagged from the start; a frame that fails to tag ends the count, and it and every later frame stay due.
pub(super) fn seal_data(
    ring: &KeyRing,
    endpoint: u32,
    frames: &mut [[u8; HEADER_LEN]],
    (staged, slots): (&[Staged], &[SourceSlot<'_>]),
) -> usize {
    if frames.is_empty() {
        return 0;
    }
    let mut digests = [[0; DATA_DIGEST_LEN]; GROUP];
    seal_tagged(ring, endpoint, frames, &mut digests, |at| {
        let slot = slots.get(usize::from(staged[at].2?))?;
        Some((slot.bytes(), slot.digest()))
    })
}

/// The return value counts frames tagged consecutively from the start of `frames`.
fn seal_headers(ring: &KeyRing, endpoint: u32, frames: &mut [[u8; HEADER_LEN]]) -> usize {
    if let [frame] = frames {
        return usize::from(tag_frame(ring, endpoint, &[], frame));
    }
    seal_tagged(ring, endpoint, frames, &mut [], |_| Some((&[], None)))
}

/// Whether a [`KeyRing::tags`] call of sixteen frames gives its last frame to the next call, given the `after` frames that follow it: when exactly one follows and `vector` reports no vector pass, so the last call tags a pair together. With the pass the call keeps its sixteenth frame, which fills a lane the pass runs whatever the count, and the frame that follows hashes alone. `vector` is asked only when one frame follows.
#[inline]
pub(super) fn yields_a_frame(after: usize, vector: impl FnOnce() -> bool) -> bool {
    after == 1 && !vector()
}

/// [`seal_tagged`] passes at most `GROUP` frames to each [`KeyRing::tags`] call.
const GROUP: usize = 16;

/// Tags each frame of `frames` over the body `body` returns for its index, up to sixteen frames to one [`KeyRing::tags`] call. A call of sixteen that one frame follows [`yields_a_frame`] to it. The return value counts frames tagged consecutively from the start of `frames`.
fn seal_tagged<'b>(
    ring: &KeyRing,
    endpoint: u32,
    frames: &mut [[u8; HEADER_LEN]],
    digests: &mut [[u8; DATA_DIGEST_LEN]],
    body: impl Fn(usize) -> Option<(&'b [u8], Option<&'b [u8; DATA_DIGEST_LEN]>)>,
) -> usize {
    let mut sealed = 0;
    while sealed < frames.len() {
        let mut end = frames.len().min(sealed + GROUP);
        if yields_a_frame(frames.len() - end, KeyRing::vector_pass_detected) {
            end -= 1;
        }
        let mut tags = [[0; TAG_LEN]; GROUP];
        let mut taken = 0;
        let mut scratch = digests.iter_mut();
        let mut input = |at: usize| {
            let travels = (endpoint, Direction::ClientToOwner);
            let (bytes, kept) = body(at)?;
            if let Some(digest) = kept {
                return ring.mac_input_digested(&frames[at], bytes.len(), travels, digest);
            }
            let payload = [bytes, &[]];
            match scratch.next() {
                Some(digest) => ring.mac_input(OWNER, &frames[at], payload, travels, digest),
                None => mac_input_for(&frames[at], payload, endpoint, Direction::ClientToOwner),
            }
        };
        if let Some(first) = input(sealed) {
            // `MacInput` has no empty value, so the first input fills the array before each slot takes its own.
            let mut inputs = [first; GROUP];
            taken = 1;
            for at in sealed + 1..end {
                let Some(input) = input(at) else {
                    break;
                };
                inputs[taken] = input;
                taken += 1;
            }
            if ring
                .tags(OWNER, &inputs[..taken], &mut tags[..taken])
                .is_none()
            {
                taken = 0;
            }
        }
        for (frame, tag) in frames[sealed..sealed + taken].iter_mut().zip(tags) {
            seal(frame, tag);
        }
        sealed += taken;
        if sealed < end {
            break;
        }
    }
    sealed
}

/// Sends `frames` through `transport`, at most [`SEND_CHUNK`] datagrams per call, until every frame went out, a call
/// returns `Ok(0)`, or the transport refuses a call as recovery due ([`DatagramError::RecoveryDue`]). A call that takes
/// a prefix of its datagrams is followed by a call that starts at the first
/// datagram it left. The GET frames at `block` leave in datagrams of up to [`MAX_PACKED_GETS`] frames cut from the
/// block's start; every other frame leaves in a datagram of its own with its payload. `taken` receives the frame range
/// of each datagram of the block that a call reports taken.
///
/// `block` lies within the fetch frames, `frames[..frames.len() - staged.len()]`, and holds GET frames only.
///
/// Returns `(done, reached, lost)` in frames, each at a datagram's end: `done` counts the frames the transport took or lost,
/// and `reached` the frames that some call carried. A failed call loses its leading datagram whole: its frames count
/// in `done` and add nothing to [`PollReport::sent`], and the next call starts at the datagram after it. A call that
/// the transport refuses as recovery due is a failed call as well, recorded with the input-output error number. It
/// loses every datagram it carried and is the last call: the transport takes nothing until its recovery ran, which
/// no call here runs, so a call for the datagrams behind the leading one would offer them a second time, and the
/// client offers a frame so refused no second time. The
/// transport reported none of the frames from `done` on taken, and the caller keeps them due. `refused` is set where
/// the transport refused a call as recovery due, and left as it stood otherwise.
///
/// The third count, `lost`, is where the frames begin that the pass's last call lost: `lost..done` holds them, and is
/// empty where that call took a datagram or took nothing. A failed call that a further call follows lost its leading
/// datagram as well, and that one is not in the range: the caller asks it for the pass's last frame alone.
///
/// A call fills an array of [`SEND_CHUNK`] datagrams, except a call whose first datagram carries every frame that
/// is left, which passes that one datagram through [`send_one`]. That is the call of a poll whose one frame is a
/// PUT frame, and the last call of any poll when the calls before it left one datagram. `send_batch` itself makes
/// the call of a poll whose frames are one datagram of fetch frames, so such a poll's frames do not come here.
#[inline(never)]
fn send_staged<'a, D: Datagrams<'a>>(
    transport: &mut D,
    (frames, header_tags): (&[[u8; HEADER_LEN]], &[[u8; TAG_LEN]]),
    block: Range<usize>,
    (staged, slots): (&[Staged], &[SourceSlot<'a>]),
    (report, refused): (&mut PollReport, &mut bool),
    mut taken: impl FnMut(Range<usize>),
) -> (usize, usize, usize) {
    let fetched = frames.len() - staged.len();
    debug_assert!(block.end <= fetched);
    // Where the datagram that starts at frame `at` ends.
    let cut = |at: usize| {
        if block.contains(&at) {
            block.end.min(at + MAX_PACKED_GETS)
        } else {
            at + 1
        }
    };
    let piece = |at: usize| {
        let slot = at.checked_sub(fetched).and_then(|at| staged[at].2)?;
        let slot = slots.get(usize::from(slot))?;
        Some((&header_tags[at], slot.piece()?, slot.resends()))
    };
    let (mut done, mut reached, mut lost) = (0, 0, 0);
    while done < frames.len() {
        let first = cut(done);
        let (sent, count) = if first == frames.len() {
            reached = first;
            (send_one(transport, &frames[done..first], piece(done)), 1)
        } else {
            const EMPTY: Outgoing<'static, 'static> = Outgoing {
                peer: OWNER,
                header: &[],
                payload: [Payload::EMPTY, Payload::EMPTY],
            };
            let mut datagrams = [EMPTY; SEND_CHUNK];
            let mut resends = [0; SEND_CHUNK];
            let (mut count, mut at) = (0, done);
            while count < SEND_CHUNK && at < frames.len() {
                let end = cut(at);
                let datagram = &mut datagrams[count];
                datagram.header = frames[at..end].as_flattened();
                if let Some((header_tag, piece, resend)) = piece(at) {
                    datagram.payload = [Payload::Inline(header_tag), Payload::Retained(piece)];
                    resends[count] = resend;
                }
                (count, at) = (count + 1, end);
            }
            reached = at;
            (
                transport.send_counted(&datagrams[..count], &resends[..count]),
                count,
            )
        };
        match sent {
            Ok(0) => {
                Sent::Blocked.record(report);
                lost = done;
                break;
            }
            Ok(took) => {
                let took = took.min(count);
                report.sent += took as u32;
                for _ in 0..took {
                    let end = cut(done);
                    if block.contains(&done) {
                        taken(done..end);
                    }
                    done = end;
                }
                lost = done;
            }
            // The transport took none of this call's datagrams and takes nothing until its recovery ran. The call counts as a failed one that lost each datagram it carried, and no call follows it: the next would offer the datagrams behind the leading one a second time.
            Err(error @ DatagramError::RecoveryDue) => {
                Sent::Failed(code_of(error)).record(report);
                *refused = true;
                lost = done;
                done = reached;
                break;
            }
            Err(error) => {
                Sent::Failed(code_of(error)).record(report);
                lost = done;
                done = first;
            }
        }
    }
    (done, reached, lost)
}

/// One transport call for one datagram: `frames` back to back as its header, and `piece` as its payload when the
/// frame carries one. Returns the call's result: `Ok(1)` when the transport took the datagram, `Ok(0)` when it
/// refused it.
#[inline(always)]
fn send_one<'a, D: Datagrams<'a>>(
    transport: &mut D,
    frames: &[[u8; HEADER_LEN]],
    piece: Option<(&[u8; TAG_LEN], SourceRange<'_, 'a>, u8)>,
) -> Result<usize, DatagramError> {
    let resend = piece.as_ref().map_or(0, |(_, _, resend)| *resend);
    let datagram = Outgoing {
        peer: OWNER,
        header: frames.as_flattened(),
        payload: match piece {
            Some((header_tag, piece, _)) => [Payload::Inline(header_tag), Payload::Retained(piece)],
            None => [Payload::EMPTY, Payload::EMPTY],
        },
    };
    transport.send_counted(std::slice::from_ref(&datagram), &[resend])
}

fn received_invalidated(invalidated: &mut VecDeque<Invalidated>, header: &Header) -> Taken {
    if invalidated.len() == INVALIDATED_INBOX {
        return Taken::Dropped;
    }
    invalidated.push_back(Invalidated {
        request: header.request,
        key: header.key,
        low: header.allocation,
        high: header.offset,
        epoch: header.epoch,
    });
    Taken::Accepted
}

/// Encodes `header` with `body`, tags it under the owner's key for `endpoint`, and sends it through `transport`.
fn transmit<'a, D: Datagrams<'a>>(
    crc: Crc32c,
    ring: &KeyRing,
    transport: &mut D,
    endpoint: u32,
    header: &Header,
    body: &[u8],
) -> Sent {
    let mut encoded = [0u8; HEADER_LEN];
    if !seal_frame(crc, ring, endpoint, header, body, &mut encoded) {
        return Sent::Failed(None);
    }
    let datagram = Outgoing {
        peer: OWNER,
        header: &encoded,
        payload: [Payload::Inline(body), Payload::EMPTY],
    };
    match transport.send(&[datagram]) {
        Ok(0) => Sent::Blocked,
        Ok(_) => Sent::Taken,
        Err(DatagramError::RecoveryDue) => Sent::Refused,
        Err(error) => Sent::Failed(code_of(error)),
    }
}

/// What a send came to: the one frame [`transmit`] sends, one transport call of [`send_staged`], or a frame that
/// failed to encode or tag. Each caller states what it does with the outcome: the bootstrap send of `send_batch`,
/// [`send_staged`] and [`Client::invalidate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sent {
    /// The transport took the frame.
    Taken,
    /// The transport call returned `Ok(0)`.
    Blocked,
    /// A frame failed to encode or tag, or the transport failed a call, with the error number when it had one.
    Failed(Option<i32>),
    /// The transport refused the call of [`transmit`] as recovery due: a failed call, recorded with the input-output error number, that its caller's pass ends at.
    Refused,
}

impl Sent {
    fn record(self, report: &mut PollReport) {
        match self {
            Self::Taken => report.sent += 1,
            Self::Blocked => report.blocked = true,
            Self::Failed(code) => report.failed = Some(code),
            Self::Refused => report.failed = Some(code_of(DatagramError::RecoveryDue)),
        }
    }
}

#[cfg(all(test, target_os = "linux", target_pointer_width = "64"))]
#[path = "client_inbox_tests.rs"]
mod inbox_tests;
