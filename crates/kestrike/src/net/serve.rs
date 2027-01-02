//! The owner's GET transfer scheduler over request state held in [`Requests`].
//!
//! The namespace owns admission, wire bindings, retained outcomes and the census.
//! [`ServeCore`] owns GET timers, send queues and per-table-slot scheduling indexes.
//! Callers must use one namespace throughout the core's lifetime.
//!
//! Invariants owned by this module:
//!
//! - A request's manifest comes from its read's verified information. DATA fragment `i` carries payload bytes `[i * 8192, min((i + 1) * 8192, total))` from at most two retained chunks. For a nonempty object, the ACK that advances `serve.base` to `manifest.count()` ends the request.
//! - A DATA fragment's body CRC32C covers exactly its payload bytes. The core keeps each retained chunk's window checksums in that chunk's row.
//! - A chunk stays retained until the receipt base passes its last fragment, or its request ends, and every device reference to its buffer returned; [`ServeCore::reap`] drops such chunks, visiting only requests whose holding bit is set, with no further ACK. A request holds at most [`BUFFERS_PER_READ`] distinct backing buffers, plus one for each read command beyond the first the core lets a request hold outstanding or granted, across retained chunks, chunks a device still reads, and its outstanding or granted read commands; the next command is granted only within that bound, wherever the client's cumulative grant stands, so a read keeps its buffers full while its client drains them, and each released chunk frees the buffer of one more command.
//! - A fragment's first send needs the client's cumulative grant to exceed its index; a retransmission needs no grant. Every datagram takes one pacing token from its peer and its wire bytes from the core's egress [`Shaper`] at staging, whose rate the caller's [`control`](ServeCore::control) steps settle just below the share of the host's bandwidth allowance whose bursts the allowance queues; a frame stages only when both admit it. The request the shaper refused keeps its turn, and the next data round visits it once the bucket holds its frame's bytes. A data round that stages nothing because the shaper refused it after its poll's replies runs before the replies of every following poll until a data round stages a frame or ends with no request waiting, and over those polls replies spend only the bytes above the refused frame's need, so once the short-request pass has staged the [`SHORT_AHEAD`] frames it may, the frame's credit accumulates however small the refill between polls and however many replies arrive; then the next poll's replies spend first again. On a shaped core the short-request pass runs behind each frame a data round stages for a read of two fragments or more, inside that round and ahead of each following data round while such a read whose receipt base stands below its fragment count is ready, whether the shaper or the batch size ended that round. It takes each ready request that has no manifest or whose manifest counts at most one fragment. Every frame the pass stages counts toward [`SHORT_AHEAD`], so between two frames a data round stages for longer reads the pass stages at most [`SHORT_AHEAD`] frames, 67,408 wire bytes, which the shaper's floor admits in 135 microseconds.
//! - Each poll stages one batch, and the caller reports its sent prefix. A data round visits the ready requests in table-slot order from its cursor and sends up to [`DATA_BURST`] frames of each visited request before it moves on. Visits throttled by the shaper or partly covered by the sent prefix keep their sent-frame count across polls, so the per-visit limit holds across polls. A visit the pacer stops before it stages a frame leaves the cursor where the visit found it. Unsent frames regain their pre-staging state, pacing tokens and shaper bytes. These rules, and the start of a wait at a first send, hold for a `send` that returns: one that unwinds leaves its batch staged, with no frame counted as sent and none restored. A caller that polled again behind it would find each of those frames taken: nothing but a retry or a repeated GET sends one again, and the headers of an empty object's frame leave the unsent sum a second time at its request's end. Reply and data rounds resume at their earliest unsent frames, and a round the shaper throttles resumes at the throttled source.
//! - An ACK that names another manifest, lowers the base or the grant, acknowledges an unsent fragment, or grants more than the window above its base changes nothing.
//! - An ACK's receipt mask names the fragments the client holds above its base; the fragments below the highest held one that the mask leaves out are holes, and the core queues them for resending ahead of new fragments, at most once per guard interval per request, so one lost fragment costs about a round trip instead of a retry interval; the guard is [`HOLE_GUARD_US`] before a request's first round and before the first round after its receipt base advances, and doubles with each further round while the base stands, up to [`HOLE_GUARD_DOUBLINGS`] times, so a request whose holes stand resends them at lengthening intervals; each resent fragment, and each resent frame of an empty object, states the request's count of hole rounds and retries, at least one, which the transport reads to choose another source port than the frame's first send; a hole round never names an unsent fragment, and a mask that does is stale. A retry falls due after a wait without progress that starts at `retry_us` and doubles with each retry since the request's last progress, up to [`RETRY_DOUBLINGS`](super::RETRY_DOUBLINGS) times, at most `attempts` times. The first retry since progress resends the last sent fragment alone, each later one restarts from the receipt base, and each clears the queued holes. A wait on a receipt counts from the first send of the frame that opens it, and from each later receipt progress and retry: from the first send of a fragment once every earlier fragment is acknowledged, and from the first send of an empty object's frame. A frame is sent once the caller's `send` reports it in its prefix, whether or not the transport took it, so a frame the caller consumed without offering it starts the wait as a frame sent and lost does; and the time of a send is the `now_us` of the poll that sends it, so the time a caller's turn spends ahead of the send counts against the wait. The wait starts at the later of the request's progress time and that send's time, which is no earlier than the chunk that ended a wait on the read where the caller's times do not step back; the hosted caller owes that rule, which `host/serve.rs` states among the caller's duties of `serve`: `now` nondecreasing on the one timeline of `Owner::poll`. A frame that opens a wait and has not gone out charges no retry and spends no attempt: the request waits on a fragment's receipt only once a poll's sent prefix held the fragment. A frame sent once and staged again, behind a retry or a duplicate GET, leaves the wait as it runs, and a fragment first sent beside an unacknowledged frame joins that frame's wait. A sent frame's retry therefore falls due at most one retry wait, with the doubling, behind the latest of the start of its wait, its send, the request's last ACK that raised the base or the grant, and the request's last retry; a tick at or behind that time counts one retry where the wait is still due, the deadline has not come and an attempt is left, and nothing here bounds when the frame is sent again. So, where the caller's times do not step back, a chunk whose first fragment opens a wait is not due for a retry until one retry wait behind that send, however late its read returned. The deadline and attempt exhaustion end the request with one ERROR. A duplicate GET with the same fingerprint and session tightens the deadline and requeues the unacknowledged work of the live request and its one read, or replays the cached terminal; a duplicate from the same session with another fingerprint is refused `ConflictingRequest`, and one from another session is refused `SessionMismatch` while the request is live and dropped with no reply once it ended.
//! - A logical end stops every send except a queued ERROR at once and drops every retained chunk no device reads. The request keeps its table slot and peer share, draining, until three conditions hold together: its ERROR, if any, was sent or cleared by a matching CANCEL or the session's retirement; every device reference to its chunks returned; and the caller's drain predicate proves its read drained.
//! - GET, ACK and CANCEL name a peer's wire ID, which the namespace resolves. [`GetOutcome::Read`] returns the namespace's table handle for subsequent read events and drain checks.
//! - GET bound: `gets` equals the namespace's live GET records, active and draining, since [`ServeCore::get`] admits each one and [`ServeCore::release_drained`] releases each one. A fresh GET is admitted only while `gets` stands below the read-backed count the core was created with, and each live GET record is charged against that count until its release. At that count a GET the namespace has room for waits as the next item states or is refused `RequestPressure` under [`PressureRefusals::reads`], settled as every pressure refusal is; a GET the namespace itself refuses keeps the namespace's refusal and its cause.
//! - When [`ServeCore::release_drained`] releases a draining GET record, the admission conditions in effect at release govern whether a waiting GET can proceed. If the client repeats the GET while it waits, the owner refuses the repeat with `RequestPressure`. A GET whose deadline passes in the wait ends `TimedOut` at the next release, or the next GET of its peer that asks to wait, that comes to it; its identity is settled with that answer, so no repeat of it starts a read.
//! - Unsent sum: each unended request contributes its admitted wire-byte bound to `unsent` until manifest binding. Binding replaces the bound with the DATA wire bytes awaiting first send from `next`; an empty object's one frame counts its headers there until its first send. Before binding, `unsent_short` includes the contribution when the bound is at most `FULL_FRAME`. After binding, `unsent_short` includes the contribution if the manifest counts at most one fragment. A request admitted with a two-fragment bound therefore enters `unsent_short` at binding if its manifest counts one fragment. Staging a first send deducts its wire bytes from the applicable sums; settling an unsent frame restores them. Ending a request removes its remaining contribution. For shaped egress, [`ServeCore::admit_bytes`] requires the new bound and the backlog ahead of it to drain `DEADLINE_MARGIN_US` ahead of the deadline. For bounds at or below `FULL_FRAME`, admission counts `unsent_short` plus, of the longer-read backlog, at most one `FULL_FRAME` and one more for each [`SHORT_AHEAD`] short requests with a frame awaiting its first send, because one longer frame stages ahead of the short-request pass and one behind each [`SHORT_AHEAD`] frames of it. For larger bounds, admission counts all of `unsent`. While DATA awaits a client grant, its wire bytes count toward the applicable sums, so a request whose client grants no fragment keeps its share of them until the request ends, at the latest at its deadline. Admission counts expired requests until [`ServeCore::tick`] ends them.
//! - A PARKED answer identifies only its frame's wire request, key and session in the peer's reply ring. [`ServeCore::queue_parked`] queues one when its caller took a GET frame for a request it holds parked, unless the peer's ring still queues that request's answer, which then answers the frame too: a ring queues one answer at most for a request. [`ServeCore::answer_read`] queues one for a request that waits on its read. The core starts none on a timer. It stages under its peer's pacer and the egress shaper, and binds no manifest: sending it, dropping it at a full ring with the count, or emptying it at a matching CANCEL, at the request's end or wake, at the chunk or read end that ends its wait on its read, or at the session's retirement changes no request. An answer and its peer's request frames share the peer's pacing tokens by a turn that the core keeps for the peer. A request frame that finds no token behind an answer, the last of the two kinds to take one, is owed the peer's next one: the answer that reaches that token first stands aside, unsent, and the poll's reply rounds end where they come back to it, so a request frame that the poll's request round reaches behind it takes the token. In a poll of replies alone ([`ServeCore::poll_replies`]) the answer stands aside as well and the turn stays owed, so the frame takes the token in the next poll that has a request round. The answer stands aside once for each owed turn, so a turn that no frame takes holds no answer back: where the poll's request round reaches no frame of the peer behind it, with none ready or with the batch or the shaper ending the round first, the answer or a request frame takes the token in a later poll, whichever that poll stages first, and the frame is owed again only where a later request round reaches it with no token behind an answer. A frame that the round does not reach in the polls in which an answer stands aside can therefore get no token while the answers take them. The turn goes back with a frame outside the prefix of the batch that `send` reports as taken: an answer there puts the turn back as it stood ahead of its staging, so an answer that never left earns no request frame a turn, while a debt behind an answer that took a token stands, and a reply of another kind there leaves the turn as it stands; a request frame there that staged behind the token of an answer that left, or on an owed turn, is owed the next token, and the next poll stages requests first and comes to that frame behind at most one visit of each ready request ahead of its slot and, on a shaped core, at most [`SHORT_AHEAD`] frames of short reads behind each frame of a longer one. A frame inside that prefix counts as sent, also where it never reached the link. A reply of another kind takes no part in the turn: it takes its token in its ring's order, ahead of an answer queued behind it, and leaves the turn as it stands, so a frame that was owed stays owed, and a request frame that finds no token behind such a reply is owed the next one where the last of the peer's answers and request frames to take a token was an answer. A request frame that finds no token behind another request frame is owed nothing, so in the polls that stage replies first a transfer that its pacer limits holds no answer of its peer back for its length. Two limits bound the turn. It is one token deep: where a poll finds several tokens of the peer, the answers of its ring or the frames of one request visit can take several before the other kind is reached, and the two take the tokens one by one only where each poll finds one. And an answer has no turn of its own: a poll that stages requests first gives the peer's token to a request frame ahead of a queued answer, and a transfer whose refills fall in such polls holds its peer's answers back.
//! - A cached terminal answers duplicates with a matching session and fingerprint while `now_us < max(deadline_us, end_us) + linger_us`, with the expiry addition saturating. Within that time it answers an ACK of its session too, with at most one reply for one ACK: the final ACK of a completed request's manifest and key counts as a replay alone, and a cached ERROR answers an ACK under its key, whichever manifest, base and grant the ACK names, since an error row holds the GET's fingerprint and neither a manifest nor a receipt base; so a reader that holds the manifest and resends ACKs alone learns of a terminal the network lost. While the ended request's own ERROR is still due, or its peer's ring still queues an ERROR of that request, that ERROR alone answers the ACK. Every other ACK that names no live request counts as stale and draws no reply. Fresh admission clears the row and advances the watermark; session retirement clears both.
//! - Bounded idle work: every request with a frame to send has its ready bit set; each unended request's due time is at most its deadline and, while it waits on receipt, its retry time, an ended request's due time is `u64::MAX`, and `tick_due_us` is at most every due time; a slot's ended bit is set exactly while it holds an ended request; a reply round runs only while a ring entry is queued, and a peer's busy bit is set exactly while its ring queues an entry, so a round jumps from an empty ring to the next peer whose ring queues one. A poll with no ready bit set reads only the ready count, a poll whose ready requests have nothing to send clears each of their bits once, and a data round visits a request whose peer is out of pacing tokens at most once per poll; a tick before its bound returns at once, and otherwise visits only requests whose due time has passed, which includes every request whose deadline or retry is due; a drain release visits only ended requests whose holding bit is clear, since an ended request keeps a chunk exactly while its holding bit is set; a reap visits only requests whose holding bit is set, which every request keeping a passed or ended chunk a device reads has, and a reap with no holding bit set reads only the holder count.

use std::marker::PhantomData;
use std::ops::Range;

use crate::storage::page_coverage::Entry as CoverageEntry;
use crate::storage::{
    Crc32c, EngineBudget, EngineBudgetExceeded, MAX_READ_AHEAD, SourceRange, ValidatedChunk,
    VerifiedReadInfo, ZeroRuns,
};

use super::datagram::{FRAME_OVERHEAD, HEADER_LEN, MAX_PAYLOAD_SLICES, Payload, PeerId};
use super::fetch::FetchConfig;
use super::frame::{DATA_DIGEST_LEN, Header, Kind, RETRY_DOUBLINGS, Status, retry_wait};
use super::geometry::{BUFFERS_PER_READ, FRAGMENT_LEN, FragmentGeometry};
use super::namespace::{Cached, Operation, Refusal, Route};
use super::pace::{Pacer, Shaper};
use super::put::next_set;
use super::requests::{RequestId, RequestPressure};
use super::served::{Outcome, Request, Requests};
use super::session::Admitted;

/// Retained chunks one request may hold: the [`BUFFERS_PER_READ`] backing buffers one fragment may span, and one more for each of up to [`MAX_READ_AHEAD`] commands ahead.
const HELD_CHUNKS: usize = BUFFERS_PER_READ as usize + MAX_READ_AHEAD as usize;

/// The shortest guard between two hole rounds of one request, in microseconds: the guard before the first round since the request's receipt base advanced. A receipt mask that still shows the holes within the guard of the last round changes nothing, so a burst of gap ACKs resends each hole once, while a lost resend is repeated on the next mask after the guard. Each round the base stands through doubles the guard before the next, up to [`HOLE_GUARD_DOUBLINGS`] times.
pub const HOLE_GUARD_US: u64 = 500;

/// Doublings of [`HOLE_GUARD_US`] while a request's receipt base stands, which bring the guard to 128 ms. A client names its standing holes every millisecond, and a request whose DATA leaves on several flows goes on receiving fragments from the others while one flow delivers nothing; the doubling spaces the resends of a standing hole up to 128 ms apart.
pub const HOLE_GUARD_DOUBLINGS: u8 = 8;

/// The maximum number of frames a data-round visit sends for its request before the round advances to the next ready request.
pub const DATA_BURST: usize = 8;

pub const SHORT_AHEAD: u8 = 8;

const FULL_FRAME: u64 = (FRAME_OVERHEAD + HEADER_LEN + FRAGMENT_LEN as usize) as u64;

const DEADLINE_MARGIN_US: u64 = {
    let rounding = 1_000;
    let link_both_ways = 2 * 250;
    let turns_and_check = 100;
    rounding + link_both_ways + turns_and_check
};

const _: () = {
    let bytes = SHORT_AHEAD as u64 * FULL_FRAME;
    assert!(bytes == 67_408 && bytes.div_ceil(Shaper::FLOOR / 1_000_000) == 135);
};

/// A value of [`ServeCore::turns`]: a PARKED answer took a pacing token of the peer, and no request frame of the peer has taken one since.
const ANSWERED: u8 = 1;
/// A value of [`ServeCore::turns`]: a request frame of the peer found no pacing token behind that answer, or the send left a request frame that had staged behind that answer's token or on an owed turn. The peer's next token is a request frame's, and the PARKED answer that reaches it first stands aside.
const OWED: u8 = 2;
/// A value of [`ServeCore::turns`]: a PARKED answer stood aside for the owed frame, once, in a poll with a request round. A request frame that spends the peer's next token leaves on the owed turn; where none does in that poll, the answer or a request frame takes the token in a later poll, whichever that poll stages first. The mark is the peer's and not one request's: it stands until an answer or a request frame of the peer takes a token, so the frame that spends it can be another request's than the one that was owed.
const YIELDED: u8 = 3;

const _: () = assert!(DATA_BURST <= u8::MAX as usize);

/// The owner queues at most one PARKED answer for a waiting read in each `READ_ANSWER_US` microseconds.
pub const READ_ANSWER_US: u64 = 100_000;

pub(super) const READ_ROUNDS: u32 = {
    let rounds = READ_ANSWER_US / (FetchConfig::DEFAULT_RETRY_US << RETRY_DOUBLINGS);
    if rounds == 0 { 1 } else { rounds as u32 }
};

/// Timing and limits of the owner's transfers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ServeConfig {
    /// Microseconds a wait on a receipt lasts without receipt progress before a retry from the base falls due, counted from the first send of the frame that opens the wait: the `now_us` of the poll whose sent prefix first holds that frame, so the interval also covers the time a caller's turn spends ahead of its send; each retry since the last progress doubles the wait, up to [`RETRY_DOUBLINGS`](super::RETRY_DOUBLINGS) times.
    pub retry_us: u64,
    /// Retries before a stalled request ends: the retries that fell due and that a tick counted, whether or not a poll sent the frames each one queued.
    pub attempts: u32,
    /// Microseconds a cached terminal outlives the later of its request's deadline and its end.
    pub linger_us: u64,
    /// Datagrams per second per peer.
    pub rate_per_sec: u64,
    /// Datagrams a peer may send at once.
    pub burst: u64,
    /// Client request slots tracked per peer: the negotiated slot cap.
    pub slots: u32,
    /// Capacity of each peer's reply ring, which queues refusals, cached-terminal replays, PUT replies, PARKED answers and the
    /// INVALIDATED acknowledgments the owner queues between polls and behind a poll's send, which occupy the ring when a
    /// receive step starts. A full ring drops the reply and counts it, an INVALIDATED excepted: a full ring refuses it
    /// uncounted, and the owner keeps it while its asker's session is active and offers it again behind each poll's send. The kept answers take the slots a send frees ahead of the next receive step's replies: a ring's room for a peer's other replies in a step is `replies` less the answers kept for that peer, and where none is left the ring drops and counts them, the peer's PUT replies among them. One receive step of the owner, the part of a poll that handles one receive
    /// call's datagrams, handles up to `OwnerConfig::batch * MAX_PACKED_GETS` GET frames. A peer's ring drops none of
    /// that step's replies when the step starts with the ring empty and `replies` is at least the replies that peer's
    /// frames in the step can draw: refusals, replays, PUT replies, the INVALIDATED answer to each repeat of an acknowledged INVALIDATE and one queued PARKED answer for each parked
    /// request, of which one peer may hold `FollowConfig::peer_followers`, and for each request that waits on its read. Of that relation start checks two parts: with
    /// joins on it refuses `replies` below `FollowConfig::peer_followers`, a ring that the answers of that many parked
    /// requests alone overfill, and with joins on or off it refuses `replies` below the floor of `OwnerError::ReplyRing`: one entry for each PUT a peer can hold and, of the GETs that fit in the places those PUTs leave and in the read-backed count, one for each it can hold parked and, where `max_wait_us` is above `READ_ANSWER_US`, one for each `READ_ROUNDS` of the others, rounded up. The caller must account for the other answers of waiting reads, a PUT's further replies, the INVALIDATED answers to repeats, refusals, replays, and entries still queued when a receive step starts.
    pub replies: u32,
    /// The longest a request may run, in microseconds, whatever duration its GET names.
    pub max_wait_us: u64,
}

impl ServeConfig {
    pub(super) const fn read_answers(gets: u32) -> u32 {
        gets.div_ceil(READ_ROUNDS)
    }
}

/// An object's verified manifest: its allocation and both lengths.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Manifest {
    pub allocation: u64,
    pub metadata_len: u32,
    pub body_len: u32,
}

impl Manifest {
    pub fn total(&self) -> u64 {
        u64::from(self.metadata_len) + u64::from(self.body_len)
    }

    pub fn count(&self) -> u32 {
        FragmentGeometry::fragments(self.total()) as u32
    }
}

/// How a request's read ended, as its caller maps it to the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadEnd {
    /// Every chunk verified, under the header this manifest describes.
    Complete(Manifest),
    Failed(Status),
}

impl From<&VerifiedReadInfo> for Manifest {
    fn from(info: &VerifiedReadInfo) -> Self {
        Self {
            allocation: info.identity().allocation,
            metadata_len: info.metadata_len(),
            body_len: info.body_len(),
        }
    }
}

/// What a GET did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GetOutcome {
    /// A new request's namespace table handle and effective deadline.
    /// The caller starts one read and reports its admission or refusal under this handle.
    Read { id: RequestId, deadline_us: u64 },
    /// A duplicate of a live request: its deadline tightened and its unacknowledged work was requeued.
    Duplicate,
    /// A duplicate of an ended request: its cached terminal was queued again.
    Replayed,
    /// Dropped without a reply: an older generation, or a duplicate of an ended request with no terminal to replay for its session.
    Dropped,
    /// Refused with a queued ERROR of this status.
    Refused(Status),
    /// The GET waits in its wire slot's cell for a place. [`ServeCore::release_drained`] admits it.
    Waiting,
}

/// The fields a GET binds, which a duplicate must repeat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Fingerprint {
    key: [u8; 32],
    metadata_cap: u32,
    body_cap: u32,
    grant: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Terminal {
    Complete(Manifest),
    Error(Status),
    Put(PutReply),
    /// INVALIDATED for the inclusive interval `(low, high)`.
    Invalidated(u64, u64),
    /// PARKED for a request the owner holds parked behind a fill.
    Parked,
    /// PARKED for a request that waits on its read: the frame [`Parked`](Self::Parked) sends, staged, shared and emptied as that one is.
    Reading,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct PutReply {
    pub(super) kind: Kind,
    pub(super) manifest: Manifest,
    /// The fragment count the frame names: a READY's and an ACK's under the upload's first fragment, a RESULT's the manifest's, and zero otherwise.
    pub(super) count: u32,
    pub(super) grant: u32,
    pub(super) status: u16,
    pub(super) index: u32,
    pub(super) offset: u64,
    pub(super) flags: u8,
}

/// A GET's retained outcome: the fingerprint a duplicate must repeat and the terminal it replays.
#[derive(Debug, Clone, Copy)]
#[cfg_attr(test, derive(PartialEq, Eq))]
pub struct GetRow {
    fingerprint: Fingerprint,
    terminal: Terminal,
}

#[cfg(test)]
impl GetRow {
    pub(super) fn completed(&self) -> Option<(Manifest, [u8; 32])> {
        match self.terminal {
            Terminal::Complete(manifest) => Some((manifest, self.fingerprint.key)),
            _ => None,
        }
    }
}

/// A frame the core sends: the request fields of its header, the session epoch it is bound to, and its payload pieces, borrowed from retained chunks until the send returns.
/// A piece from a chunk that can be a transmit source carries its source range as well as its bytes.
/// The caller fills the principal, key epoch, boot nonces, sequence and the header epoch from `epoch`, then tags it.
#[derive(Debug, Clone, Copy)]
pub struct Out<'c, 'a> {
    pub peer: PeerId,
    pub epoch: u64,
    pub header: Header,
    pub payload: [Payload<'c, 'a>; MAX_PAYLOAD_SLICES],
    /// The crc32c of the payload pieces together, computed at staging from the retained chunks.
    pub body_crc: u32,
    /// `Some` holds the DATA fragment's body digest for the request's session; `None` leaves digest computation to the sender.
    pub digest: Option<[u8; DATA_DIGEST_LEN]>,
    pub resend: u8,
}

/// The frames of one poll's batch in staging order.
pub trait Frames<'c, 'a>: Iterator<Item = Out<'c, 'a>> {
    /// The frame behind the last one handed over, where the two are one body's run: consecutive new fragments of one request. Their headers differ in their sequence and in what [`Fragment`] holds. Its payload goes to `payload`, which the caller hands over empty. `None` hands nothing over and leaves the frame to [`next`](Iterator::next).
    fn follow<'b>(
        &mut self,
        payload: &mut [Payload<'b, 'a>; MAX_PAYLOAD_SLICES],
    ) -> Option<Fragment>
    where
        'c: 'b;
}

/// What a frame inside a run has apart from the frames of the run ahead of it, its sequence left out.
#[derive(Debug, Clone, Copy)]
pub struct Fragment {
    pub index: u32,
    pub offset: u64,
    pub len: u32,
    /// As in [`Out`], and so is the digest.
    pub body_crc: u32,
    pub digest: Option<[u8; DATA_DIGEST_LEN]>,
}

/// A verified read delivery binds a chunk's payload range to its window checksums.
pub struct ChunkInput<'w, C> {
    pub range: Range<u64>,
    pub chunk: C,
    pub window_crcs: &'w [u32],
    /// Entry `i` holds the CRC of the chunk's bytes in fragment `first + i`, where `first` indexes the fragment containing the chunk's first payload byte.
    pub body_crcs: &'w [u32],
    /// When bit `i` of `digest_valid` is set, `digests[i]` holds the body digest under the request's session for the fragment at offset `i` from the fragment containing the chunk's first byte.
    pub digests: &'w [[u8; DATA_DIGEST_LEN]],
    pub digest_valid: u64,
}

/// A retained chunk's bytes, whether a device still reads them, and the checksum of any range of them.
pub trait Chunk: AsRef<[u8]> {
    /// Whether a device holds a reference to the chunk's buffer, which then stays retained.
    fn device_held(&self) -> bool;

    /// The crc32c of `range` of [`as_ref`](AsRef::as_ref)'s bytes under `crc`, given `window_crcs`, the verified checksums the chunk arrived with, and `runs`, the caller's store of zero runs, which a chunk deriving the checksum from those checksums reads and fills.
    fn crc(
        &self,
        crc: Crc32c,
        runs: &mut ZeroRuns,
        window_crcs: &[u32],
        range: Range<usize>,
    ) -> u32;
}

/// A chunk in arena `'a`, which can give a transmit source over a range of its bytes.
pub trait Retained<'a>: Chunk {
    /// The source over `range` of [`as_ref`](AsRef::as_ref)'s bytes, or `None` for a chunk a device cannot read in place.
    fn source(&self, range: Range<usize>) -> Option<SourceRange<'_, 'a>>;
}

impl Chunk for ValidatedChunk<'_> {
    fn device_held(&self) -> bool {
        ValidatedChunk::device_held(self)
    }

    fn crc(
        &self,
        crc: Crc32c,
        runs: &mut ZeroRuns,
        window_crcs: &[u32],
        range: Range<usize>,
    ) -> u32 {
        ValidatedChunk::crc(self, crc, runs, window_crcs, range)
    }
}

impl<'a> Retained<'a> for ValidatedChunk<'a> {
    fn source(&self, range: Range<usize>) -> Option<SourceRange<'_, 'a>> {
        ValidatedChunk::source(self, range)
    }
}

/// Test chunks live on the heap, so no device holds a reference to them, and their checksums fold over their bytes.
#[cfg(test)]
impl Chunk for Box<[u8]> {
    fn device_held(&self) -> bool {
        false
    }

    fn crc(
        &self,
        crc: Crc32c,
        _runs: &mut ZeroRuns,
        _window_crcs: &[u32],
        range: Range<usize>,
    ) -> u32 {
        crc.checksum(&self[range])
    }
}

/// Test chunks live on the heap, so a device cannot read them in place.
#[cfg(test)]
impl Retained<'_> for Box<[u8]> {
    fn source(&self, _range: Range<usize>) -> Option<SourceRange<'_, 'static>> {
        None
    }
}

/// A GET as the core weighs it.
#[derive(Debug, Clone, Copy)]
struct Ask {
    session: Admitted,
    request: u64,
    fingerprint: Fingerprint,
    deadline_us: u64,
}

#[derive(Debug, Clone, Copy)]
struct Reply {
    table: Option<RequestId>,
    peer: PeerId,
    epoch: u64,
    request: u64,
    key: [u8; 32],
    terminal: Terminal,
    /// A published fill's first PUT RESULT, which [`ServeCore::put_results_queued`] counts while a ring holds it.
    first: bool,
}

/// `Asker` identifies the wire INVALIDATE that an INVALIDATED response answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Asker {
    pub(super) peer: PeerId,
    pub(super) epoch: u64,
    pub(super) request: u64,
    /// The session sequence of the INVALIDATE frame, which orders same-session resends of one entry by send order.
    pub(super) sequence: u64,
}

/// A request as its frames name it: the epoch of the session they come under and the request's wire ID. A later session of the peer can reuse a wire ID, so the two together name one request of a peer. They are integers of one width, and the type keeps a caller of the functions that take it, those of the PARKED answers, from passing them in the other order.
#[derive(Debug, Clone, Copy)]
pub(super) struct WireRequest {
    pub(super) epoch: u64,
    pub(super) request: u64,
}

/// One request being served.
#[cfg_attr(test, derive(Clone, Debug))]
pub struct Serve<C> {
    peer: PeerId,
    epoch: u64,
    request: u64,
    fingerprint: Fingerprint,
    deadline_us: u64,
    manifest: Option<Manifest>,
    /// Retained chunks in payload order, the earlier first, filled from the first slot and compacted toward it, so a later slot holds a chunk only while every earlier slot does; a chunk the receipt passed, or of an ended request, stays while a device still reads it.
    chunks: [Option<Held<C>>; HELD_CHUNKS],
    /// `held` caches the retained chunk count for scalar-only grant checks.
    held: u8,
    runs: ZeroRuns,
    /// Read commands outstanding or granted: the first one from the read's start, and each one granted since whose chunk has not arrived.
    commanded: u8,
    /// The read completed; its manifest is `manifest`.
    read_complete: bool,
    base: u32,
    granted: u32,
    /// The lowest fragment not yet sent.
    next: u32,
    /// The next fragment of a retransmission round; at `next` when none is under way.
    resend: u32,
    /// Fragments the client's receipt mask showed missing below one it holds, bit `i` for fragment `base + i`; each is resent ahead of new fragments and its bit cleared at staging.
    holes: u64,
    /// When the last hole round was queued.
    holes_at_us: u64,
    /// Hole rounds queued since the receipt base last advanced, at most [`HOLE_GUARD_DOUBLINGS`]; the guard before the next round is [`HOLE_GUARD_US`] doubled this many times.
    hole_rounds: u8,
    empty_due: bool,
    error_due: Option<Status>,
    /// The time the request's retry wait counts from, which also spaces the PARKED answers of a wait on its read. These write it: the request's admission; its wake from a parked wait; the end of a wait on its read whose last PARKED answer was queued at or behind the time as it then stood, so a grant raised behind that answer leaves the time at its ACK when the chunk or the read's end arrives; the start of a wait on a receipt; an ACK that raises the base or the grant; and a retry. A wait on a receipt starts at the first send of a fragment once every earlier fragment is acknowledged, and at the first send of an empty object's frame: the poll whose sent prefix holds the frame keeps the later of the time and its own `now_us`, which is the time of the send, so the wait starts no earlier than the chunk that ended a wait on the read where the caller's times do not step back. No other send writes the time, so no send delays the retry of a frame sent before it, and a staging that the sent prefix leaves out writes nothing.
    progress_us: u64,
    /// `answered_us` holds the time of the last PARKED answer the serve core queued for the request's present wait on its read, and zero outside such a wait.
    answered_us: u64,
    attempts: u32,
    ended: bool,
    /// [`PeerGets::ending`] counts the request from read start or request end, whichever comes first.
    ending: bool,
    /// The request is outside any wait on receipt and its due time bounds only its deadline, so the next wait it starts arms its retry. The read's end that makes an empty object's frame due sets the flag, and so does a tick that finds the request outside any wait with its retry time passed. On an unended request only the start of a wait clears it, in the poll whose sent prefix holds the first send of a fragment behind acknowledged earlier fragments or of an empty object's frame. The request's end clears it as well. So an unended request whose empty object's frame is due is disarmed exactly while that frame has never gone out.
    disarmed: bool,
    /// `charged` holds the read's admitted wire-byte bound in `unsent` until the manifest binds.
    charged: u64,
}

/// Each retained chunk keeps its zero-based row index when slots compact. Staging uses that index to read the corresponding row in the core's checksum and digest tables.
#[cfg_attr(test, derive(Clone, Debug))]
struct Held<C> {
    range: Range<u64>,
    chunk: C,
    row: u32,
}

impl<C> Held<C> {
    /// Whether every payload byte of `range` lies in the chunk.
    #[inline]
    fn holds(&self, range: &Range<u64>) -> bool {
        self.range.start <= range.start && range.end <= self.range.end
    }

    /// The place of payload bytes `range`, which the chunk [`holds`](Self::holds), among the chunk's own.
    #[inline]
    fn within(&self, range: &Range<u64>) -> Range<usize> {
        (range.start - self.range.start) as usize..(range.end - self.range.start) as usize
    }

    /// The chunk's bytes `within` as a transmit source where the chunk can be one.
    #[inline]
    fn payload<'c, 'a>(&'c self, within: Range<usize>) -> Payload<'c, 'a>
    where
        C: Retained<'a>,
    {
        match self.chunk.source(within.clone()) {
            Some(source) => Payload::Retained(source),
            None => Payload::Inline(&self.chunk.as_ref()[within]),
        }
    }
}

/// One chunk's fate under a reap.
#[derive(Clone, Copy)]
struct Retain {
    /// The chunk stays in the request's `chunks`.
    keep: bool,
    /// The chunk stays only because a device reads it, which sets the request's holding bit.
    holding: bool,
}

impl<C: Chunk> Serve<C> {
    /// Drops every chunk the receipt passed, or every chunk once the request ended, whose last device reference returned, keeping the rest in payload order; returns whether such a chunk stays because a device reads it, which the caller stores as the request's holding bit.
    #[inline(always)]
    fn reap(&mut self) -> bool {
        debug_assert!(
            (self.chunks.iter().skip(usize::from(self.held))).all(Option::is_none),
            "slot {:?} holds a chunk at or past the held count {}",
            self.chunks.iter().rposition(Option::is_some),
            self.held
        );
        let horizon = self.horizon();
        let (mut kept, mut holding) = (0, false);
        // A kept chunk swaps down past the dropped ones before it, which keeps payload order; with none dropped, every chunk stays in place.
        for at in 0..usize::from(self.held).min(HELD_CHUNKS) {
            let retain = Self::retain(&self.chunks[at], horizon);
            holding |= retain.holding;
            if retain.keep {
                if kept != at {
                    self.chunks.swap(kept, at);
                }
                kept += 1;
            } else if self.chunks[at].is_some() {
                self.chunks[at] = None;
            }
        }
        self.held = kept as u8;
        holding
    }

    /// Whether the chunk `held` stays retained under `horizon`, and whether it stays only because a device reads it.
    #[inline(always)]
    fn retain(held: &Option<Held<C>>, horizon: u64) -> Retain {
        let Some(Held { range, chunk, .. }) = held else {
            return Retain {
                keep: false,
                holding: false,
            };
        };
        if range.end > horizon {
            return Retain {
                keep: true,
                holding: false,
            };
        }
        let device = chunk.device_held();
        Retain {
            keep: device,
            holding: device,
        }
    }

    /// The payload offset below which chunks left retention: the receipt base's bytes, or every offset once the base covers the whole payload, the request ended, or while no manifest is bound.
    fn horizon(&self) -> u64 {
        let released = u64::from(self.base) * u64::from(FRAGMENT_LEN);
        let total = self.manifest.map_or(0, |manifest| manifest.total());
        if self.ended || released >= total {
            u64::MAX
        } else {
            released
        }
    }

    fn awaits_read(&self) -> bool {
        if self.ended || self.read_complete || self.awaits_receipt() {
            return false;
        }
        let Some(manifest) = self.manifest else {
            return true;
        };
        match candidate_frame(self) {
            Some(Next::Data {
                index, offset, len, ..
            }) => {
                index + 1 == manifest.count()
                    || cover(self.held_chunks(), &(offset..offset + u64::from(len))).is_none()
            }
            Some(Next::Error(_) | Next::Empty) => false,
            None => self.next >= manifest.count(),
        }
    }
}

impl<C> Serve<C> {
    /// The request as its frames name it.
    fn asked(&self) -> WireRequest {
        WireRequest {
            epoch: self.epoch,
            request: self.request,
        }
    }

    fn admitted(ask: &Ask, now_us: u64) -> Self {
        Self {
            peer: ask.session.peer,
            epoch: ask.session.epoch,
            request: ask.request,
            fingerprint: ask.fingerprint,
            deadline_us: ask.deadline_us,
            manifest: None,
            chunks: [const { None }; HELD_CHUNKS],
            held: 0,
            runs: ZeroRuns::new(),
            commanded: 0,
            read_complete: false,
            base: 0,
            granted: ask.fingerprint.grant,
            next: 0,
            resend: 0,
            holes: 0,
            holes_at_us: 0,
            hole_rounds: 0,
            empty_due: false,
            error_due: None,
            progress_us: now_us,
            answered_us: 0,
            attempts: 0,
            ended: false,
            ending: false,
            disarmed: false,
            charged: 0,
        }
    }

    /// The request's deadline, which a duplicate only tightens.
    pub(super) fn deadline_us(&self) -> u64 {
        self.deadline_us
    }

    pub(super) fn peer(&self) -> PeerId {
        self.peer
    }

    pub(super) fn key(&self) -> [u8; 32] {
        self.fingerprint.key
    }

    /// The slots holding chunks: the first `held`, since the slots compact toward the first.
    #[inline(always)]
    fn held_chunks(&self) -> &[Option<Held<C>>] {
        &self.chunks[..usize::from(self.held).min(HELD_CHUNKS)]
    }

    fn retry_at(&self, retry_us: u64) -> Option<u64> {
        self.awaits_receipt()
            .then(|| self.retry_from_progress(retry_us))
    }

    /// The request waits for a receipt while any sent fragment or empty-object frame remains unacknowledged. When the read ends and an empty-object frame becomes due, the request is disarmed. The frame's first send arms the request until receipt.
    fn awaits_receipt(&self) -> bool {
        self.empty_sent()
            || self
                .manifest
                .is_some_and(|manifest| self.base < self.next.min(manifest.count()))
    }

    fn rests(&self) -> bool {
        self.manifest.is_some_and(|manifest| manifest.count() == 1)
            && (self.base, self.next) == (0, 1)
            && !self.ended
    }

    /// An empty object's frame went out and waits for its ACK. The flag reads so for an unended request alone, as `disarmed` states.
    fn empty_sent(&self) -> bool {
        self.awaits_empty() && !self.disarmed
    }

    /// The count a frame sent again states, by which the transport picks its source port: the hole rounds and retries since the request's last progress, and 1 where a duplicate GET drew the frame ahead of both.
    fn repeats(&self) -> u8 {
        let retries = self.attempts.min(u32::from(u8::MAX)) as u8;
        self.hole_rounds.saturating_add(retries).max(1)
    }

    fn awaits_empty(&self) -> bool {
        self.read_complete && self.manifest.is_some_and(|manifest| manifest.count() == 0)
    }

    /// The request's next retry time from its progress time: `retry_us` doubled once for each retry since its last progress, up to [`RETRY_DOUBLINGS`](super::RETRY_DOUBLINGS) times.
    fn retry_from_progress(&self, retry_us: u64) -> u64 {
        self.progress_us
            .saturating_add(retry_wait(retry_us, self.attempts))
    }

    /// The wire bytes the core's unsent sum holds for an unended request.
    fn unsent(&self) -> u64 {
        match self.manifest {
            Some(_) if self.empty_sent() => 0,
            Some(manifest) => unsent_bytes(manifest.total(), self.next),
            None => self.charged,
        }
    }

    fn short(&self) -> bool {
        match self.manifest {
            Some(manifest) => manifest.count() <= 1,
            None => self.charged <= FULL_FRAME,
        }
    }

    fn unsent_short(&self) -> u64 {
        if self.short() { self.unsent() } else { 0 }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct PeerGets {
    /// `live` counts the peer's active and draining GET records.
    live: u32,
    /// `ending` counts each live GET from read start or request end, whichever comes first.
    ending: u32,
    /// `waiting` counts the peer's occupied cells of [`ServeCore::waiting`].
    waiting: u32,
}

/// Each entry stores the indices of its prior and next entries. Each list uses a sentinel entry after the member entries.
#[cfg_attr(test, derive(Clone, Debug))]
struct Lists(Box<[[u32; 2]]>);

impl Lists {
    fn charge(members: usize, lists: usize) -> usize {
        (members + lists) * size_of::<[u32; 2]>()
    }

    fn new(members: usize, lists: usize) -> Self {
        Self((0..(members + lists) as u32).map(|at| [at; 2]).collect())
    }

    #[inline]
    fn insert(&mut self, at: u32, next: u32) {
        let [prior, _] = self.0[next as usize];
        self.0[at as usize] = [prior, next];
        self.0[prior as usize][1] = at;
        self.0[next as usize][0] = at;
    }

    #[inline]
    fn unlink(&mut self, at: u32) {
        let [prior, next] = self.0[at as usize];
        self.0[prior as usize][1] = next;
        self.0[next as usize][0] = prior;
        self.0[at as usize] = [at; 2];
    }

    fn forward(&self, end: u32) -> impl Iterator<Item = u32> {
        let next = move |at: u32| Some(self.0[at as usize][1]).filter(|at| *at != end);
        std::iter::successors(next(end), move |at| next(*at))
    }

    fn backward(&self, end: u32) -> impl Iterator<Item = u32> {
        let prior = move |at: u32| Some(self.0[at as usize][0]).filter(|at| *at != end);
        std::iter::successors(prior(end), move |at| prior(*at))
    }
}

/// Counters over the core's life.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ServeReport {
    pub requests: u64,
    pub duplicates: u64,
    pub replays: u64,
    pub retries: u64,
    pub completed: u64,
    /// GETs that a later GET or PUT BEGIN on their wire slot ended.
    pub superseded: u64,
    /// Counts superseded GETs that sent all fragments of a nonempty manifest.
    pub superseded_whole: u64,
    pub given_up: u64,
    /// ERROR frames of admitted requests the send call reported consumed. Reply-ring ERRORs count in
    /// [`errors_by_status`](Self::errors_by_status) alone.
    pub errors: u64,
    /// ACKs rejected as stale.
    pub stale_acks: u64,
    /// Fragments resent from hole rounds.
    pub hole_resends: u64,
    /// The egress shaper's rate at the report, in bytes per second.
    pub shaped_bytes_per_s: u64,
    /// Replies dropped because the reply queue was full. An INVALIDATED that a full ring refuses is not among them, whether the owner keeps it or drops it with its asker's ended session.
    pub dropped_replies: u64,
    /// The most replies one peer's ring held at once over the core's life, out of `reply_capacity`.
    pub reply_high_water: u32,
    /// Each peer's reply ring's width.
    pub reply_capacity: u32,
    /// ERROR frames the send call reported consumed, including ones it dropped after a failed send, indexed by
    /// status code minus one. Both an admitted request's ERROR and a reply-ring `Terminal::Error` count.
    pub errors_by_status: [u64; STATUSES],
    /// GET refusals at [`ServeCore::get`] by status; `refused_by_status` uses the status code minus one as its index.
    pub refused_by_status: [u64; STATUSES],
    /// `refused_pressure` splits the `RequestPressure` entry of `refused_by_status` by cause.
    pub refused_pressure: PressureRefusals,
    /// `refused_draining` counts the `RequestPressure` refusals of a GET that arrived while an ended request still drained.
    pub refused_draining: u64,
    /// `waited` counts GETs that wait for a place; `woken` counts the subset that [`ServeCore::release_drained`] admits.
    pub waited: u64,
    pub woken: u64,
    /// `refused_deadline` counts one refusal per call to [`ServeCore::admit_bytes`] when the shaped backlog, including the proposed read, would drain less than `DEADLINE_MARGIN_US` ahead of the read's deadline, or the read has at most that much time left.
    pub refused_deadline: u64,
}

/// `busy` counts [`NamespaceRefusal::Busy`](super::NamespaceRefusal::Busy) refusals for GETs; `peer` and `table` count [`RequestPressure::Peer`] and [`RequestPressure::Table`] refusals, respectively. When the namespace has capacity, `reads` counts GET refusals at the read-backed limit, and `peer` also counts GET refusals when the requesting peer holds `get_places` live GET records and every common place is in use.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PressureRefusals {
    pub busy: u64,
    pub peer: u64,
    pub table: u64,
    pub reads: u64,
}

/// An ERROR frame carries a status code from 1 through [`Status::Covered`].
pub const STATUSES: usize = Status::Covered as usize;

impl ServeReport {
    /// ERROR frames of `status` the send call reported consumed.
    pub fn errors_of(&self, status: Status) -> u64 {
        self.errors_by_status[status as usize - 1]
    }

    /// The result counts GET refusals with `status`.
    pub fn refused_of(&self, status: Status) -> u64 {
        self.refused_by_status[status as usize - 1]
    }
}

/// A frame the current poll staged. Settling restores the state changed by staging for frames left unsent. The hand-over builds each frame's header from `source`.
#[derive(Debug, Clone, Copy)]
struct Staged {
    peer: PeerId,
    epoch: u64,
    source: Source,
    /// The datagram's bytes on the wire, which the shaper charged at staging and returns if the datagram goes unsent.
    bytes: u64,
    /// The visit's frames ahead of this one: those the visit sent in earlier polls plus those staged before it in this poll. Replies use zero.
    burst: u8,
    /// The peer's pacing turn as it stood ahead of this frame's staging. [`ServeCore::settle`] reads it for a frame outside the prefix the send took: an answer puts that turn back, and a request frame that staged behind the token of an answer that left, or on an owed turn, is owed the peer's next token.
    turn: u8,
    /// `Some` for a frame of the short-request pass: the pass's count as it stood ahead of this frame's staging, which [`ServeCore::settle`] puts back for a frame outside the prefix the send took, or zero where the pass was not owed: the count then stays as the round left it.
    ahead: Option<u8>,
}

#[derive(Debug, Clone, Copy)]
enum Source {
    /// The ring entry at this index of `replies`, which the ring passed and which holds the reply until the frame settles.
    Reply(u32),
    Empty(RequestId),
    Error(RequestId, Status),
    Data {
        id: RequestId,
        index: u32,
        offset: u64,
        len: u32,
        /// The request's `next` and `resend` before staging.
        prior_next: u32,
        prior_resend: u32,
        /// The fragment came from a hole round, which cleared its hole bit and left `next` and `resend` as they were.
        hole: bool,
        rounds: u8,
        /// The crc32c of the fragment's payload, from the retained chunks.
        body_crc: u32,
        /// The fragment's body digest, when the row of the chunk that holds the fragment's last byte cached it.
        digest: Option<[u8; DATA_DIGEST_LEN]>,
    },
}

/// GET scheduling and egress state indexed by the caller's namespace table slots.
/// Each admitted GET's chunks and transfer progress live in [`Serve`] records
/// within that namespace.
pub struct ServeCore {
    config: ServeConfig,
    ended_since_scan: bool,
    release_due: bool,
    pacers: Box<[Pacer]>,
    /// The core's request-frame egress, shaped to the learned allowance share.
    shaper: Shaper,
    /// The byte cost of the cursor request's frame the shaper refused last. A bucket below it ends the data round at once, and the refused request keeps its turn. Zero admits a visit. `mark`, `unmark` and ending a request clear it, because the request's next frame may change.
    egress_need: u64,
    /// Whether the next poll stages replies before requests; see [`poll`](Self::poll). While requests stage first, replies leave `egress_need` bytes in the bucket for the waiting request.
    replies_first: bool,
    /// Each peer's reply ring, `replies` entries at `peer * replies`.
    replies: Box<[Option<Reply>]>,
    /// Each peer's oldest queued reply and queued count.
    reply_heads: Box<[(u32, u32)]>,
    /// Ring entries queued over every peer, emptied ones included until their ring passes them; a reply round runs only while this is positive.
    queued: u32,
    /// Ring entries that hold a published fill's first PUT RESULT, from its queueing until a send takes it or the ring drops it.
    put_results: u32,
    /// One bit per peer, set exactly while the peer's ring queues an entry, so a reply round visits only those peers.
    reply_busy: Box<[u64]>,
    /// Each peer's pacing turn between its PARKED answers and its request frames: zero, [`ANSWERED`], [`OWED`] or [`YIELDED`]. A request frame that finds no token behind an answer is owed the peer's next one, and one that finds none behind another request frame is owed nothing, so in the polls that stage replies first, and where each finds one token of the peer, answers and request frames take a slow pacer's tokens in turn. A reply of another kind takes no part in the turn and leaves it as it stands. [`settle`](Self::settle) settles the turn of each frame outside the prefix the send took.
    turns: Box<[u8]>,
    /// The first peer the next reply round visits.
    reply_cursor: u16,
    /// The first request slot the next data round visits.
    cursor: u32,
    /// The slot whose visit the next data round continues, and the frames that visit already sent.
    open_burst: Option<(u32, u8)>,
    /// At most every unended request's due time, so a tick before it returns at once.
    tick_due_us: u64,
    /// One bit per table slot, set for every request that may have a frame to send; a data round visits only set slots and clears a bit whose request has none.
    ready: Box<[u64]>,
    /// Set bits in `ready`.
    ready_count: u32,
    /// Ready bits a data round set aside for requests whose peer was out of pacing tokens; empty between polls.
    deferred: Box<[u64]>,
    /// Each table slot's due time: for an unended request, at most its deadline and, unless it is disarmed, its retry from its progress time; `u64::MAX` for a free slot or an ended request.
    due: Box<[u64]>,
    /// One bit per table slot, set exactly while the slot holds an ended request.
    ended: Box<[u64]>,
    /// One bit per table slot, set while its request keeps a chunk the receipt passed, or a chunk of an ended request, because a device still reads it.
    holding: Box<[u64]>,
    /// Set bits in `holding`, which bound a reap's scan: a reap stops after visiting this many, and returns at once at zero.
    holders: u32,
    /// One bit per table slot, set exactly while the slot's request has a manifest of two fragments or more.
    long: Box<[u64]>,
    /// `ahead.0` is the first request slot the next short-request pass visits. `ahead.1` counts the frames the pass may stage before a data round next stages a frame for a longer read. `ahead.2` is set while the pass is owed to the short reads: a longer read's frame left, the send left a frame of the pass behind it, and the pass has not ended since. A short read is owed nothing until one batch held its frame behind a longer read's that left: where a batch takes no frame of a read ahead of that, one more frame of the longer read goes first. While a batch holds only answers and frames of an owed pass and the send takes the answers alone, the count stands and no frame of the longer read is staged; no frame of a read leaves in that time.
    ahead: (u32, u8, bool),
    /// The current poll's batch; its capacity, the batch size, caps a poll's budget.
    staged: Vec<Staged>,
    report: ServeReport,
    /// Read commands one request may have outstanding or granted: one, plus the commands its volume reads ahead.
    commands: u8,
    /// The live GET records, active and draining: [`get`](Self::get) raises it at an admission and [`release_drained`](Self::release_drained) lowers it at a release.
    gets: u32,
    /// The GET records the caller's reads back at once: a fresh GET is admitted only while `gets` stands below it.
    read_backed: u32,
    peer_gets: Box<[PeerGets]>,
    /// Once a peer holds `get_places` live GET records, each further GET requires a free common place. This rule reserves the rest of the peer's share for its PUTs.
    get_places: u32,
    common_gets: u32,
    /// `common_held` is the sum over the peers of the live GET records each holds past `get_places`; it is at most `common_gets`.
    common_held: u32,
    /// Each wire slot has one cell for a fresh GET waiting for a place. Peer `p`'s cells start at `p * config.slots`.
    waiting: Box<[Option<Ask>]>,
    waits: Lists,
    /// The occupied cells of `waiting`.
    waiters: u32,
    rested: Lists,
    offered: bool,
    /// One bit per table slot, set while the slot holds a record that a release admitted from the wait and that [`take_woken`](Self::take_woken) has not handed to the caller.
    woken: Box<[u64]>,
    /// `unsent` counts DATA wire bytes awaiting first transmission across unended requests. Each request contributes its admitted bound until its manifest binds, then the wire bytes from fragment `next` onward.
    unsent: u64,
    /// `unsent_short.0` sums `unsent()` across unended requests for which `short()` is true. `unsent_short.1` counts those requests with `unsent() > 0`, each one fragment awaiting first transmission.
    unsent_short: (u64, u32),
    /// The checksum mechanism DATA fragments' body crcs come from.
    crc: Crc32c,
    /// Table slot `s` owns rows `s * rows` up to `(s + 1) * rows` of each of the three tables below. A chunk keeps one of its slot's rows from delivery until it is dropped.
    rows: usize,
    window_crcs: Box<[u32]>,
    /// Entries of one row: the most windows one chunk spans.
    windows: usize,
    /// Each retained chunk has a row of `fragments` entries for body digests. Slot `i` corresponds to fragment `first + i`, where `first` contains the chunk's first payload byte. The row caches digests for fragments that end in the chunk.
    digests: Box<[[u8; DATA_DIGEST_LEN]]>,
    /// One word per row: bit `i` is set while entry `i` of the row holds the digest of the retained chunk's fragment.
    digest_valid: Box<[u64]>,
    /// `fragments` is the digest-row width computed by [`digest_row`](Self::digest_row) from `windows`. The row covers the fragment indices a chunk can touch when each window is at most one fragment long, starting with the fragment containing the chunk's first payload byte. `fragments` is zero when a row would require more than 64 validity bits, disabling digest caching.
    fragments: usize,
    body_crcs: Box<[u32]>,
    body_crcs_held: Box<[u8]>,
}

impl ServeCore {
    /// Returns the bytes a core charges beyond its namespace, or `None` for a geometry it refuses: one whose charge overflows, or whose reply rings hold more than `2^31` entries for one peer or more than `u32::MAX` over every peer, the bounds `ReplyBound` names. `request_slots` sizes the table, `batch` counts staged frames, `windows` caps windows per chunk, and `read_ahead` counts commands the volume reads ahead.
    pub fn charge(
        config: &ServeConfig,
        peers: u16,
        request_slots: u32,
        batch: u32,
        windows: u32,
        read_ahead: u8,
    ) -> Option<usize> {
        let rows = (request_slots as usize).checked_mul(Self::slot_rows(read_ahead))?;
        rows.checked_mul(windows as usize)?
            .checked_mul(size_of::<u32>())?
            .checked_add(
                rows.checked_mul(Self::digest_row(windows))?
                    .checked_mul(DATA_DIGEST_LEN)?,
            )?
            .checked_add(rows.checked_mul(size_of::<u64>())?)?
            .checked_add(
                rows.checked_mul(Self::digest_row(windows))?
                    .checked_mul(size_of::<u32>())?,
            )?
            .checked_add(rows)?
            .checked_add(usize::from(peers) * size_of::<Pacer>())?
            .checked_add(
                Self::reply_entries(config.replies, peers)
                    .ok()?
                    .checked_mul(size_of::<Option<Reply>>())?,
            )?
            .checked_add(usize::from(peers) * size_of::<(u32, u32)>())?
            .checked_add(usize::from(peers) * size_of::<u8>())?
            .checked_add(usize::from(peers) * size_of::<PeerGets>())?
            .checked_add(Self::ready_words(u32::from(peers)) * size_of::<u64>())?
            .checked_add(6 * Self::ready_words(request_slots) * size_of::<u64>())?
            .checked_add((request_slots as usize) * size_of::<u64>())?
            .checked_add(Lists::charge(request_slots as usize, 1))?
            .checked_add(
                (config.slots as usize)
                    .checked_mul(usize::from(peers))?
                    .checked_mul(size_of::<Option<Ask>>())?,
            )?
            .checked_add(Lists::charge(
                config.slots as usize * usize::from(peers),
                usize::from(peers),
            ))?
            .checked_add((batch as usize).checked_mul(size_of::<Staged>())?)
    }

    /// The entries of `peers` reply rings of `replies` entries each, or the first bound that geometry passes, in the order of [`ReplyBound`]'s variants. Within the two bounds every `u32` of the rings' arithmetic is exact. With a peer or more, a geometry past one of them holds at least `2^31` entries, more than a hundred gigabytes of rings. The bound's name leaves this module nowhere: [`charge`](Self::charge) answers `None` and [`replies_fit`](Self::replies_fit) `false` for each, and no error, status or report carries it.
    fn reply_entries(replies: u32, peers: u16) -> Result<usize, ReplyBound> {
        let entries = u64::from(replies) * u64::from(peers);
        if replies > 1 << 31 {
            return Err(ReplyBound::Ring);
        }
        if entries > u64::from(u32::MAX) {
            return Err(ReplyBound::Count);
        }
        Ok(entries as usize)
    }

    /// Whether `peers` reply rings of `replies` entries each lie within the bounds of the rings' arithmetic, so an owner's start names the refused field ahead of its charge.
    pub(super) fn replies_fit(replies: u32, peers: u16) -> bool {
        Self::reply_entries(replies, peers).is_ok()
    }

    /// The clamp keeps one slot's rows within the [`HELD_CHUNKS`] chunk slots of a request.
    fn slot_rows(read_ahead: u8) -> usize {
        BUFFERS_PER_READ as usize + usize::from(read_ahead.min(MAX_READ_AHEAD))
    }

    /// Entries of one digest row for chunks of `windows` windows: one per window and one more, or zero when a word of valid bits cannot cover them.
    pub(super) fn digest_row(windows: u32) -> usize {
        let fragments = windows as usize + 1;
        if fragments <= u64::BITS as usize {
            fragments
        } else {
            0
        }
    }

    /// Words of a one-bit-per-slot set over `request_slots` table slots.
    fn ready_words(request_slots: u32) -> usize {
        (request_slots as usize).div_ceil(u64::BITS as usize)
    }

    /// Callers must use one namespace throughout the core's lifetime.
    /// A poll stages at most `batch` frames. Each delivered chunk supplies at most
    /// `windows` verified checksums for DATA body CRCs.
    /// Construction charges [`charge`](Self::charge) bytes beyond the namespace.
    /// A request holds at most `read_ahead` read commands beyond its current one.
    /// At most `read_backed` GET records are live at once, the count the caller's read records and response buffers back; a count of the table's slots or more leaves admission to the namespace alone.
    /// The core alone admits and releases the GET records of its namespace, and its count of live GET records holds only under that.
    ///
    /// # Errors
    ///
    /// Returns `EngineBudgetExceeded` if the charge exceeds the remaining budget, or if
    /// [`charge`](Self::charge) refuses the geometry, whatever the budget's limit;
    /// `budget` stays unchanged. For a refused geometry the error's `requested` reads
    /// `usize::MAX`, which marks the refusal and counts no bytes.
    pub fn new<C, F>(
        config: ServeConfig,
        requests: &Requests<C, F>,
        batch: u32,
        now_us: u64,
        (windows, read_ahead, read_backed, (get_places, common_gets)): (u32, u8, u32, (u32, u32)),
        budget: &mut EngineBudget,
    ) -> Result<Self, EngineBudgetExceeded> {
        let (request_slots, peers) = (requests.table().slots(), requests.table().peers());
        // A geometry the charge refuses fits no budget: a limit of `usize::MAX` would take a charge of that size.
        let Some(bytes) = Self::charge(&config, peers, request_slots, batch, windows, read_ahead)
        else {
            return Err(EngineBudgetExceeded {
                limit: budget.limit(),
                used: budget.used(),
                requested: usize::MAX,
            });
        };
        debug_assert!(
            read_ahead <= MAX_READ_AHEAD,
            "attach refuses deeper read-ahead"
        );
        budget.charge(bytes)?;
        let words = Self::ready_words(request_slots);
        let due = vec![u64::MAX; request_slots as usize].into_boxed_slice();
        let slot_rows = Self::slot_rows(read_ahead);
        let rows = request_slots as usize * slot_rows;
        let window_crcs = vec![0; rows * windows as usize].into_boxed_slice();
        let fragments = Self::digest_row(windows);
        Ok(Self {
            config,
            ended_since_scan: false,
            release_due: false,
            pacers: vec![Pacer::new(config.rate_per_sec, config.burst, now_us); usize::from(peers)]
                .into_boxed_slice(),
            shaper: Shaper::new(now_us),
            egress_need: 0,
            replies_first: true,
            replies: vec![None; config.replies as usize * usize::from(peers)].into_boxed_slice(),
            reply_heads: vec![(0, 0); usize::from(peers)].into_boxed_slice(),
            queued: 0,
            put_results: 0,
            reply_busy: vec![0; Self::ready_words(u32::from(peers))].into_boxed_slice(),
            turns: vec![0; usize::from(peers)].into_boxed_slice(),
            reply_cursor: 0,
            cursor: 0,
            open_burst: None,
            tick_due_us: u64::MAX,
            ready: vec![0; words].into_boxed_slice(),
            ready_count: 0,
            deferred: vec![0; words].into_boxed_slice(),
            due,
            ended: vec![0; words].into_boxed_slice(),
            holding: vec![0; words].into_boxed_slice(),
            holders: 0,
            long: vec![0; words].into_boxed_slice(),
            ahead: (0, 0, false),
            staged: Vec::with_capacity(batch as usize),
            report: ServeReport::default(),
            commands: 1 + read_ahead.min(MAX_READ_AHEAD),
            gets: 0,
            read_backed,
            peer_gets: vec![PeerGets::default(); usize::from(peers)].into_boxed_slice(),
            get_places,
            common_gets,
            common_held: 0,
            waiting: vec![None; config.slots as usize * usize::from(peers)].into_boxed_slice(),
            waits: Lists::new(
                config.slots as usize * usize::from(peers),
                usize::from(peers),
            ),
            waiters: 0,
            rested: Lists::new(request_slots as usize, 1),
            offered: false,
            woken: vec![0; words].into_boxed_slice(),
            unsent: 0,
            unsent_short: (0, 0),
            crc: Crc32c::detect(),
            rows: slot_rows,
            window_crcs,
            windows: windows as usize,
            digests: vec![[0; DATA_DIGEST_LEN]; rows * fragments].into_boxed_slice(),
            digest_valid: vec![0; rows].into_boxed_slice(),
            fragments,
            body_crcs: vec![0; rows * fragments].into_boxed_slice(),
            body_crcs_held: vec![0; rows].into_boxed_slice(),
        })
    }

    pub fn report(&self) -> ServeReport {
        ServeReport {
            shaped_bytes_per_s: self.shaper.rate(),
            reply_capacity: self.config.replies,
            ..self.report
        }
    }

    /// The live GET records as the core counts them, which a test holds to the table's own.
    #[cfg(test)]
    pub(super) fn live_gets(&self) -> u32 {
        self.gets
    }

    #[cfg(test)]
    pub(super) fn common_held(&self) -> u32 {
        self.common_held
    }

    #[cfg(test)]
    pub(super) fn peer_counts(&self, peer: PeerId) -> (u32, u32, u32) {
        let gets = self.peer_gets[usize::from(peer.0)];
        (gets.live, gets.ending, gets.waiting)
    }

    #[cfg(test)]
    pub(super) fn waits_at(&self, peer: PeerId, slot: u16) -> bool {
        let at = self.cell(peer, slot);
        at.is_some_and(|at| self.waiting[at].is_some())
    }

    pub(super) fn count_refused_draining(&mut self) {
        self.report.refused_draining += 1;
    }

    /// Lifts the GET bound, which leaves admission to the namespace alone: the plant of the bound's control.
    #[cfg(test)]
    pub(super) fn lift_get_bound(&mut self) {
        self.read_backed = u32::MAX;
    }

    /// When the egress shaper's next control step is due.
    pub fn control_due_us(&self) -> u64 {
        self.shaper.control_due_us()
    }

    /// `exceeded` is the transport's cumulative count of datagrams the host's bandwidth allowance queued or dropped; `None` means the count is unavailable.
    pub fn control(&mut self, now_us: u64, exceeded: Option<u64>) {
        self.shaper.control(now_us, exceeded);
    }

    /// Starts the count's comparison anew behind a restart of the transport's device ([`Shaper::forget_exceeded`]).
    pub(super) fn forget_exceeded(&mut self) {
        self.shaper.forget_exceeded();
    }

    pub(super) fn take_ends(&mut self) -> bool {
        std::mem::take(&mut self.ended_since_scan)
    }

    pub(super) fn take_release_due(&mut self) -> bool {
        std::mem::take(&mut self.release_due)
    }

    /// One bit per table slot, set exactly while the slot holds an ended request.
    pub(super) fn ended_slots(&self) -> &[u64] {
        &self.ended
    }

    pub(super) fn holding_slots(&self) -> &[u64] {
        &self.holding
    }

    /// Peer `peer`'s entries of a per-peer array of `width` entries each, or `None` for a peer outside the core.
    fn of_peer<T>(entries: &mut [T], peer: PeerId, width: u32) -> Option<&mut [T]> {
        let width = width as usize;
        entries.get_mut(usize::from(peer.0) * width..(usize::from(peer.0) + 1) * width)
    }

    /// Marks request `id` as possibly having a frame to send.
    #[inline]
    fn mark(&mut self, id: RequestId) {
        let slot = usize::from(id.slot());
        let (word, bit) = (&mut self.ready[slot / 64], 1 << (slot % 64));
        self.ready_count += u32::from(*word & bit == 0);
        *word |= bit;
        self.egress_need = 0;
    }

    #[inline]
    fn unmark(&mut self, slot: u32) {
        let slot = slot as usize;
        let (word, bit) = (&mut self.ready[slot / 64], 1 << (slot % 64));
        self.ready_count -= u32::from(*word & bit != 0);
        *word &= !bit;
        self.egress_need = 0;
    }

    /// The first set ready bit at or after `from`, wrapping once to the slots before it.
    #[inline]
    fn next_ready(&self, from: u32) -> Option<u32> {
        next_set_wrapping(&self.ready, from)
    }

    pub(super) fn takes_reply(&self, peer: PeerId) -> bool {
        let ring = self.reply_heads.get(usize::from(peer.0));
        ring.is_some_and(|(_, len)| *len < self.config.replies)
    }

    /// Queues `reply` on its peer's ring and returns whether the ring took it; a full ring, or a peer outside the core, drops it and counts the drop.
    #[inline(always)]
    fn queue_reply(&mut self, reply: Reply) -> bool {
        let width = self.config.replies;
        let Some((head, len)) = self.reply_heads.get_mut(usize::from(reply.peer.0)) else {
            self.report.dropped_replies += 1;
            return false;
        };
        if *len == width {
            self.report.dropped_replies += 1;
            return false;
        }
        let mut tail = *head + *len;
        if tail >= width {
            tail -= width;
        }
        let at = usize::from(reply.peer.0) * width as usize + tail as usize;
        self.replies[at] = Some(reply);
        *len += 1;
        self.report.reply_high_water = self.report.reply_high_water.max(*len);
        self.queued += 1;
        self.set_busy(reply.peer.0);
        true
    }

    /// Whether a reply ring holds a published fill's first PUT RESULT: the fill published and no send has taken its
    /// acknowledgment. A replay of a retained terminal stays out of the count. Reads one counter.
    pub(super) fn put_results_queued(&self) -> bool {
        #[cfg(test)]
        if super::owner_drain_tests::planted(super::owner_drain_tests::Plant::ReplaysCounted) {
            return (self.replies.iter().flatten()).any(
                |reply| matches!(reply.terminal, Terminal::Put(put) if put.kind == Kind::PutResult),
            );
        }
        self.put_results > 0
    }

    #[inline]
    fn set_busy(&mut self, peer: u16) {
        self.reply_busy[usize::from(peer) / 64] |= 1 << (peer % 64);
    }

    /// The first peer at or after `from` whose ring queues an entry, wrapping once to the peers before it; `from` itself when no ring queues one.
    #[inline]
    fn next_busy(&self, from: u16) -> u16 {
        next_set_wrapping(&self.reply_busy, u32::from(from)).map_or(from, |peer| peer as u16)
    }

    /// Passes `peer`'s ring over its oldest entry and clears the peer's busy bit when the ring empties.
    #[inline]
    fn pass_reply(&mut self, peer: u16) {
        let width = self.config.replies;
        let (head, len) = &mut self.reply_heads[usize::from(peer)];
        *head = if *head + 1 == width { 0 } else { *head + 1 };
        *len -= 1;
        self.queued -= 1;
        self.reply_busy[usize::from(peer) / 64] &= !(u64::from(*len == 0) << (peer % 64));
    }

    /// Appends `frame` to the poll's batch. A round stages only below the poll's budget, which the batch's capacity caps, so the batch keeps its allocation.
    #[inline(always)]
    fn stage(&mut self, frame: Staged) {
        assert!(
            self.staged.len() < self.staged.capacity(),
            "a round stages within the poll's batch"
        );
        self.staged.push(frame);
    }

    /// Stages `peer`'s oldest queued reply, if one is queued and the peer's pacing admits it; an entry that a CANCEL, or a PARKED answer's request at its wake or end, emptied leaves the ring without a send. A PARKED answer, of a parked request or of a waiting read, stands aside unsent where the peer's turn is owed to a request frame: once for each owed turn in a poll with a request round, which `round` names, and with the turn left owed in a poll without one.
    #[inline(never)]
    fn stage_reply(&mut self, peer: u16, now_us: u64, round: bool) -> Step {
        let (head, len) = self.reply_heads[usize::from(peer)];
        if len == 0 {
            return Step::Idle;
        }
        let at = usize::from(peer) * self.config.replies as usize + head as usize;
        let Some(reply) = self.replies[at] else {
            self.pass_reply(peer);
            return Step::Passed;
        };
        let pacer = &mut self.pacers[usize::from(peer)];
        if !pacer.ready(now_us) {
            return Step::Paced;
        }
        let answer = matches!(reply.terminal, Terminal::Parked | Terminal::Reading);
        #[cfg(test)]
        let answer = answer
            && !(reply.terminal == Terminal::Parked
                && super::parked::planted(super::parked::Plant::AnswerUnturned));
        let turn = &mut self.turns[usize::from(peer)];
        if answer && *turn == OWED {
            if round {
                *turn = YIELDED;
            }
            return Step::Aside;
        }
        // A terminal reply consists only of its header. While requests stage first, replies spend only the bucket credit above the waiting request's `egress_need`.
        let bytes = wire_bytes(0);
        let reserved = if self.replies_first {
            0
        } else {
            self.egress_need
        };
        if !self.shaper.ready(now_us, bytes.saturating_add(reserved)) {
            return Step::Throttled;
        }
        pacer.spend();
        let before = *turn;
        // An answer takes the turn. A reply of another kind takes no part in the turn and leaves it as it stands.
        if answer {
            *turn = ANSWERED;
        }
        let taken = self.shaper.take(now_us, bytes);
        debug_assert!(taken, "the shaper admits the bytes it reported ready");
        self.pass_reply(peer);
        self.stage(Staged {
            peer: reply.peer,
            epoch: reply.epoch,
            source: Source::Reply(at as u32),
            bytes,
            burst: 0,
            turn: before,
            ahead: None,
        });
        Step::Sent
    }

    /// Takes an admitted GET at `now_us`, admitting a fresh request into `requests` or answering a duplicate from it.
    pub fn get<C: Chunk, F>(
        &mut self,
        requests: &mut Requests<C, F>,
        session: Admitted,
        header: &Header,
        now_us: u64,
    ) -> GetOutcome {
        debug_assert_eq!(requests.table().slots() as usize, self.due.len());
        let id = RequestId::from_wire(header.request);
        let fingerprint = Fingerprint {
            key: header.key,
            metadata_cap: header.metadata_len,
            body_cap: header.body_len,
            grant: header.grant,
        };
        let wait_us = (u64::from(header.remaining_ms) * 1000).min(self.config.max_wait_us);
        let deadline_us = now_us.saturating_add(wait_us);
        let ask = Ask {
            session,
            request: header.request,
            fingerprint,
            deadline_us,
        };
        if u32::from(id.slot()) >= session.caps.slots {
            return self.refuse(&ask, Status::InvalidRequest);
        }
        if header.grant > session.caps.window {
            // The refusal settles a fresh identity, so no GET under this request ID is admitted after its ERROR. A retransmission is refused again, and the same ID with another grant conflicts with the retained row.
            return self.settle_refused(requests, &ask, Status::InvalidRequest, now_us);
        }
        match requests.route(session.peer, id, Operation::Get) {
            Route::Outside => return self.refuse(&ask, Status::InvalidRequest),
            Route::Older | Route::WrongOperation => return GetOutcome::Dropped,
            Route::Same { active, cached } => {
                return self.duplicate(requests, &ask, active, cached, now_us);
            }
            Route::Fresh => {}
        }
        let serve = || Request::Get(Serve::admitted(&ask, now_us));
        // The bound stands behind the namespace's own checks: at the bound the namespace is asked first, and its refusal answers where it has one, so a table whose every slot a read backs is refused as it is without the bound.
        let places = self.has_place(session.peer);
        let fits = self.gets < self.read_backed && places;
        // A GET that waits binds no slot yet, so the namespace takes an older one of its wire slot for fresh.
        let older = fits && self.newer_waits(session.peer, id);
        let admitted = if fits && !older {
            requests.admit(session.peer, id, serve).map(Some)
        } else {
            requests.vacancy(session.peer, id).map(|_| None)
        };
        let table = match admitted {
            Ok(Some(table)) => {
                self.leave(session.peer, id, true);
                table
            }
            Ok(None) if older => return GetOutcome::Dropped,
            Err(Refusal::Outside) => return self.refuse(&ask, Status::InvalidRequest),
            Err(Refusal::Stale) => return GetOutcome::Dropped,
            Err(Refusal::Exhausted) => return self.refuse(&ask, Status::CounterExhausted),
            refused @ (Ok(None) | Err(Refusal::Busy | Refusal::Pressure(_))) => {
                if !matches!(refused, Err(Refusal::Busy)) && self.wait(requests, &ask, now_us) {
                    return GetOutcome::Waiting;
                }
                match refused {
                    Ok(_) if places => self.report.refused_pressure.reads += 1,
                    Ok(_) => self.report.refused_pressure.peer += 1,
                    Err(Refusal::Busy) => self.report.refused_pressure.busy += 1,
                    Err(Refusal::Pressure(RequestPressure::Peer)) => {
                        self.report.refused_pressure.peer += 1;
                    }
                    Err(_) => self.report.refused_pressure.table += 1,
                }
                // The refusal settles the identity, so no retransmission starts
                // a read the refused client never drives. On a free slot a
                // retransmission replays the refusal. On a slot a request
                // still binds the namespace keeps the refused generation
                // alone: a retransmission is refused again while the binding
                // lasts and dropped once it frees.
                return self.settle_refused(requests, &ask, Status::RequestPressure, now_us);
            }
        };
        self.count_admitted(table, &ask, now_us);
        GetOutcome::Read {
            id: table,
            deadline_us,
        }
    }

    fn count_admitted(&mut self, table: RequestId, ask: &Ask, now_us: u64) {
        self.report.requests += 1;
        self.gets += 1;
        let held = &mut self.peer_gets[usize::from(ask.session.peer.0)].live;
        self.common_held += u32::from(*held >= self.get_places);
        *held += 1;
        // The due time covers a retry from admission too, so a wait that starts before it passes needs no arming.
        self.arm(
            table,
            (ask.deadline_us).min(now_us.saturating_add(self.config.retry_us)),
        );
    }

    fn has_place(&self, peer: PeerId) -> bool {
        (self.peer_gets.get(usize::from(peer.0)))
            .is_some_and(|gets| gets.live < self.get_places || self.common_held < self.common_gets)
    }

    #[inline]
    pub(super) fn make_place<C: Chunk, F>(
        &mut self,
        requests: &mut Requests<C, F>,
        peer: PeerId,
        wire: RequestId,
        now_us: u64,
    ) -> bool {
        let placed = self.gets < self.read_backed && self.has_place(peer);
        !placed && self.give_up_oldest(requests, peer, wire, now_us)
    }

    #[inline(never)]
    fn give_up_oldest<C: Chunk, F>(
        &mut self,
        requests: &mut Requests<C, F>,
        peer: PeerId,
        wire: RequestId,
        now_us: u64,
    ) -> bool {
        let fresh = requests.vacancy(peer, wire);
        if !matches!(fresh, Ok(_) | Err(Refusal::Pressure(_))) {
            return false;
        }
        let (placed, own) = (self.has_place(peer), self.get_places);
        self.give_up_first(requests, now_us, |of, gets| {
            placed || gets.live > own || of == peer
        })
    }

    fn give_up_first<C: Chunk, F>(
        &mut self,
        requests: &mut Requests<C, F>,
        now_us: u64,
        gives: impl Fn(PeerId, PeerGets) -> bool,
    ) -> bool {
        let gives = |serve: &Serve<C>| {
            let gets = self.peer_gets[usize::from(serve.peer.0)];
            let mut chunks = serve.chunks.iter().flatten();
            gives(serve.peer, gets) && !chunks.any(|held| held.chunk.device_held())
        };
        let oldest = (self.rested.forward(self.due.len() as u32))
            .filter_map(|slot| requests.table().live_id(slot))
            .find(|id| requests.serve(*id).is_some_and(gives));
        let Some((id, serve)) = oldest.and_then(|id| Some((id, requests.serve(id)?))) else {
            return false;
        };
        let (peer, wire) = (serve.peer, RequestId::from_wire(serve.request));
        self.report.given_up += 1;
        self.end_silently(requests, id, Terminal::Error(Status::Cancelled), now_us);
        requests.give_up(peer, wire.slot(), id);
        true
    }

    fn cell(&self, peer: PeerId, slot: u16) -> Option<usize> {
        let width = self.config.slots as usize;
        let at = usize::from(peer.0) * width + usize::from(slot);
        (usize::from(slot) < width && at < self.waiting.len()).then_some(at)
    }

    /// The GET that waits for a place under wire slot `slot` of `peer`.
    #[inline]
    fn waiter(&self, peer: PeerId, slot: u16) -> Option<&Ask> {
        if self.waiters == 0 {
            return None;
        }
        self.waiting[self.cell(peer, slot)?].as_ref()
    }

    /// Whether a GET of a later generation than `wire`'s waits for a place under its wire slot.
    #[inline]
    pub(super) fn newer_waits(&self, peer: PeerId, wire: RequestId) -> bool {
        let waiting = self.waiter(peer, wire.slot());
        waiting.is_some_and(|ask| ask.request > wire.wire())
    }

    fn leave(&mut self, peer: PeerId, wire: RequestId, own: bool) {
        if self.waiters == 0 {
            return;
        }
        let Some(at) = self.cell(peer, wire.slot()) else {
            return;
        };
        let left = self.waiting[at].is_some_and(|kept| {
            let kept = RequestId::from_wire(kept.request).generation();
            kept < wire.generation() || (own && kept == wire.generation())
        });
        if left {
            self.take_waiting(at);
        }
    }

    fn take_waiting(&mut self, at: usize) {
        self.waiting[at] = None;
        self.waits.unlink(at as u32);
        self.waiters -= 1;
        self.peer_gets[at / self.config.slots as usize].waiting -= 1;
    }

    fn waits_end(&self, peer: PeerId) -> u32 {
        self.waiting.len() as u32 + u32::from(peer.0)
    }

    fn enlist(&mut self, at: usize, ask: &Ask) {
        let end = self.waits_end(ask.session.peer);
        let behind = |kept: &u32| {
            let kept_at = *kept as usize;
            let due = self.waiting[kept_at].map(|kept| kept.deadline_us);
            (due, kept_at) > (Some(ask.deadline_us), at)
        };
        let next = self.waits.backward(end).take_while(behind).last();
        self.waits.insert(at as u32, next.unwrap_or(end));
    }

    fn walked<C: Chunk, F>(&self, requests: &Requests<C, F>, peer: PeerId) -> PeerGets {
        let table = requests.table();
        let mut gets = PeerGets::default();
        for id in (0..table.high_water()).filter_map(|slot| table.live_id(slot)) {
            if let Some(serve) = requests.serve(id).filter(|serve| serve.peer == peer) {
                gets.live += 1;
                gets.ending += u32::from(serve.ending);
            }
        }
        let asks = self.waiting.iter().flatten();
        gets.waiting = asks.filter(|ask| ask.session.peer == peer).count() as u32;
        gets
    }

    fn wait<C: Chunk, F>(&mut self, requests: &mut Requests<C, F>, ask: &Ask, now_us: u64) -> bool {
        let peer = ask.session.peer;
        let wire = RequestId::from_wire(ask.request);
        let Some(at) = self.cell(peer, wire.slot()) else {
            return false;
        };
        if let Some(kept) = self.waiting[at] {
            let kept = RequestId::from_wire(kept.request).generation();
            if kept > wire.generation() {
                return false;
            }
            self.take_waiting(at);
            if kept == wire.generation() {
                return false;
            }
        }
        while let Some((kept, past)) = self
            .first_waiting(peer)
            .filter(|(_, ask)| ask.deadline_us <= now_us)
            .map(|(kept, ask)| (kept, *ask))
        {
            self.take_waiting(kept);
            self.settle_refused(requests, &past, Status::TimedOut, now_us);
        }
        debug_assert_eq!(
            self.peer_gets[usize::from(peer.0)],
            self.walked(requests, peer),
            "the counts of peer {} match a walk",
            peer.0
        );
        let gets = &mut self.peer_gets[usize::from(peer.0)];
        if gets.waiting >= gets.ending {
            return false;
        }
        gets.waiting += 1;
        self.enlist(at, ask);
        self.waiting[at] = Some(*ask);
        self.waiters += 1;
        self.offered = true;
        self.report.waited += 1;
        true
    }

    /// The waiting GET of `peer` with the earliest deadline: the head of the peer's list, which stands in that order, so a release that takes several out visits each once.
    fn first_waiting(&self, peer: PeerId) -> Option<(usize, &Ask)> {
        let at = self.waits.forward(self.waits_end(peer)).next()? as usize;
        #[cfg(test)]
        WAIT_VISITS.with(|total| total.set(total.get() + 1));
        Some((at, self.waiting[at].as_ref()?))
    }

    /// Among eligible GETs, `next_waiting` prefers `peer`'s GETs, then the earliest deadline, then the lowest cell index.
    fn next_waiting(&self, peer: PeerId, now_us: u64) -> Option<(usize, Ask)> {
        let placed = |peer: &PeerId| self.gets < self.read_backed && self.has_place(*peer);
        let own = self
            .first_waiting(peer)
            .filter(|(_, ask)| ask.deadline_us <= now_us || placed(&peer));
        let next = own.or_else(|| {
            let peers = (0..self.peer_gets.len() as u16).map(PeerId);
            let others = peers
                .filter(placed)
                .filter_map(|peer| self.first_waiting(peer));
            others.min_by_key(|&(at, ask)| (ask.deadline_us, at))
        });
        next.map(|(at, ask)| (at, *ask))
    }

    fn admit_waiting<C: Chunk, F>(
        &mut self,
        requests: &mut Requests<C, F>,
        peer: PeerId,
        now_us: u64,
    ) {
        while let Some((at, ask)) = self.next_waiting(peer, now_us) {
            if ask.deadline_us <= now_us {
                self.take_waiting(at);
                self.settle_refused(requests, &ask, Status::TimedOut, now_us);
                continue;
            }
            let (peer, wire) = (ask.session.peer, RequestId::from_wire(ask.request));
            let admitted =
                requests.admit(peer, wire, || Request::Get(Serve::admitted(&ask, now_us)));
            if matches!(admitted, Err(Refusal::Pressure(_))) {
                return;
            }
            self.take_waiting(at);
            if let Ok(table) = admitted {
                self.report.woken += 1;
                self.count_admitted(table, &ask, now_us);
                let slot = usize::from(table.slot());
                self.woken[slot / 64] |= 1 << (slot % 64);
                return;
            }
        }
    }

    pub(super) fn waiting(&self) -> u32 {
        self.waiters
    }

    pub(super) fn take_woken<C: Chunk, F>(
        &mut self,
        requests: &Requests<C, F>,
    ) -> Option<(RequestId, PeerId, [u8; 32], u64)> {
        while let Some(slot) = next_set(&self.woken, 0) {
            let at = slot as usize;
            self.woken[at / 64] &= !(1 << (at % 64));
            let id = requests.table().live_id(slot);
            if let Some((id, serve)) = id.and_then(|id| Some((id, requests.serve(id)?)))
                && !serve.ended
            {
                return Some((id, serve.peer, serve.fingerprint.key, serve.deadline_us));
            }
        }
        None
    }

    fn duplicate<C: Chunk, F>(
        &mut self,
        requests: &mut Requests<C, F>,
        ask: &Ask,
        active: Option<RequestId>,
        cached: Option<Cached<Outcome>>,
        now_us: u64,
    ) -> GetOutcome {
        self.report.duplicates += 1;
        if let Some(table) = active
            && let Some(serve) = requests.serve_mut(table)
            && !serve.ended
        {
            if serve.epoch != ask.session.epoch {
                return self.refuse(ask, Status::SessionMismatch);
            }
            if serve.fingerprint != ask.fingerprint {
                return self.refuse(ask, Status::ConflictingRequest);
            }
            serve.deadline_us = serve.deadline_us.min(ask.deadline_us);
            #[cfg(test)]
            if super::parked::planted(super::parked::Plant::DuplicateExtends) {
                serve.deadline_us = serve.deadline_us.max(ask.deadline_us);
            }
            serve.empty_due |= serve.awaits_empty();
            serve.resend = serve.base;
            let deadline_us = serve.deadline_us;
            self.arm(table, deadline_us);
            self.mark(table);
            return GetOutcome::Duplicate;
        }
        match cached.and_then(|row| row.current(ask.session.epoch, now_us)) {
            Some(Outcome::Get(row)) => {
                if row.fingerprint != ask.fingerprint {
                    return self.refuse(ask, Status::ConflictingRequest);
                }
                let pending = active
                    .and_then(|table| requests.serve(table))
                    .is_some_and(|serve| serve.error_due.is_some());
                if pending {
                    // The pending ERROR answers this duplicate too.
                    return GetOutcome::Replayed;
                }
                self.report.replays += 1;
                if !matches!(row.terminal, Terminal::Complete(_)) {
                    self.queue_reply(Reply {
                        table: active,
                        peer: ask.session.peer,
                        epoch: ask.session.epoch,
                        request: ask.request,
                        key: ask.fingerprint.key,
                        terminal: row.terminal,
                        first: false,
                    });
                }
                GetOutcome::Replayed
            }
            _ => GetOutcome::Dropped,
        }
    }

    /// Queues a PUT reply; `table` names the PUT's ended record when `put` is a PUT ERROR that tells the client the upload ended, and the sent prefix then frees the record's wire binding.
    #[inline]
    pub(super) fn queue_put(
        &mut self,
        table: Option<RequestId>,
        peer: PeerId,
        epoch: u64,
        request: u64,
        key: [u8; 32],
        put: PutReply,
    ) {
        debug_assert!(
            table.is_none() || put.kind == Kind::PutError,
            "only a PUT ERROR names its record"
        );
        self.queue_reply(Reply {
            table,
            peer,
            epoch,
            request,
            key,
            terminal: Terminal::Put(put),
            first: false,
        });
    }

    /// Queues `put`, the first PUT RESULT of a fill that just published. [`put_results_queued`](Self::put_results_queued) counts it while its peer's ring holds it; a full ring drops it uncounted.
    #[inline]
    pub(super) fn queue_put_result(
        &mut self,
        peer: PeerId,
        epoch: u64,
        request: u64,
        key: [u8; 32],
        put: PutReply,
    ) {
        debug_assert_eq!(put.kind, Kind::PutResult, "a fill's own result");
        let queued = self.queue_reply(Reply {
            table: None,
            peer,
            epoch,
            request,
            key,
            terminal: Terminal::Put(put),
            first: true,
        });
        self.put_results += u32::from(queued);
    }

    /// Answers a GET frame of the request `asked` names, for `key`, with PARKED on `peer`'s ring, which holds one queued answer at most for a request: a frame that finds its request's answer still queued is answered by it, and any other frame queues one unless the ring is full. The answer names no record and changes no request, whether it is sent, dropped by a full ring with the count, or emptied by a CANCEL of the same session, request and key, by the request's end or wake, or by the session's retirement.
    #[inline]
    pub(super) fn queue_parked(
        &mut self,
        peer: PeerId,
        asked: WireRequest,
        key: [u8; 32],
    ) -> Answer {
        self.queue_answer(peer, asked, key, Terminal::Parked)
    }

    fn queue_answer(
        &mut self,
        peer: PeerId,
        asked: WireRequest,
        key: [u8; 32],
        terminal: Terminal,
    ) -> Answer {
        let shared = self.parked_at(peer, asked, &key).is_some();
        #[cfg(test)]
        let shared = shared && !super::parked::planted(super::parked::Plant::AnswerEach);
        if shared {
            return Answer::Shared;
        }
        let queued = self.queue_reply(Reply {
            table: None,
            peer,
            epoch: asked.epoch,
            request: asked.request,
            key,
            terminal,
            first: false,
        });
        if queued {
            Answer::Queued
        } else {
            Answer::Dropped
        }
    }

    /// The index in `replies` of the PARKED answer `peer`'s ring queues for the request `asked` names and `key`. It reads the ring's queued entries from its head, at most the ring's width and none while the ring is empty.
    fn parked_at(&self, peer: PeerId, asked: WireRequest, key: &[u8; 32]) -> Option<usize> {
        self.queued_at(peer, asked.epoch, asked.request, key, |terminal| {
            matches!(terminal, Terminal::Parked | Terminal::Reading)
        })
    }

    /// The index in `replies` of the first entry `peer`'s ring queues for wire request `request` and `key` under session `epoch` whose terminal `wanted` takes. It reads the ring's queued entries from its head, at most the ring's width and none while the ring is empty.
    fn queued_at(
        &self,
        peer: PeerId,
        epoch: u64,
        request: u64,
        key: &[u8; 32],
        wanted: impl Fn(&Terminal) -> bool,
    ) -> Option<usize> {
        let width = self.config.replies as usize;
        let &(head, len) = self.reply_heads.get(usize::from(peer.0))?;
        let ring = usize::from(peer.0) * width;
        (head as usize..head as usize + len as usize)
            .map(|at| ring + if at >= width { at - width } else { at })
            .find(|&at| {
                self.replies[at].is_some_and(|reply| {
                    wanted(&reply.terminal)
                        && reply.epoch == epoch
                        && reply.request == request
                        && reply.key == *key
                })
            })
    }

    /// Empties the PARKED answer `peer`'s ring queues for the request `asked` names and `key`, if it queues one, so the ring passes the entry without a send and the answer spends no pacing token ahead of the request's first DATA frame or ERROR.
    fn clear_parked(&mut self, peer: PeerId, asked: WireRequest, key: &[u8; 32]) {
        if let Some(at) = self.parked_at(peer, asked, key) {
            self.replies[at] = None;
        }
    }

    pub(super) fn clear_authority(
        &mut self,
        peer: PeerId,
        epoch: u64,
        request: u64,
        key: &[u8; 32],
    ) {
        let authority = |terminal: &Terminal| matches!(terminal, Terminal::Put(put) if put.kind == Kind::PutAuthority);
        if let Some(at) = self.queued_at(peer, epoch, request, key, authority) {
            self.replies[at] = None;
        }
    }

    pub(super) fn replies_full(&self, peer: PeerId) -> bool {
        let heads = self.reply_heads.get(usize::from(peer.0));
        heads.is_some_and(|&(_, len)| len == self.config.replies)
    }

    /// Offers INVALIDATED answering request `request` of key `key` under session `epoch`, for the interval `interval`, to `asker`'s reply ring and returns whether the ring took it. A full ring takes nothing and counts no drop: the caller decides whether it keeps the answer and offers it again. `asker` names a peer of the core, as every admitted session does.
    #[must_use = "a full ring took nothing, and the caller decides whether it keeps the answer"]
    pub(super) fn queue_invalidated(
        &mut self,
        asker: Asker,
        (key, interval): CoverageEntry,
    ) -> bool {
        if self.replies_full(asker.peer) {
            return false;
        }
        self.queue_reply(Reply {
            table: None,
            peer: asker.peer,
            epoch: asker.epoch,
            request: asker.request,
            key,
            terminal: Terminal::Invalidated(interval.low().0, interval.high().0),
            first: false,
        })
    }

    /// Answers `ask` with an ERROR of `status` and settles its identity with that answer retained, so a repeat starts no read.
    fn settle_refused<C: Chunk, F>(
        &mut self,
        requests: &mut Requests<C, F>,
        ask: &Ask,
        status: Status,
        now_us: u64,
    ) -> GetOutcome {
        let linger = self.config.linger_us;
        let cached = Cached {
            epoch: ask.session.epoch,
            expires_us: ask.deadline_us.max(now_us).saturating_add(linger),
            outcome: Outcome::Get(GetRow {
                fingerprint: ask.fingerprint,
                terminal: Terminal::Error(status),
            }),
        };
        let wire = RequestId::from_wire(ask.request);
        requests.settle(ask.session.peer, wire, Some(cached));
        self.refuse(ask, status)
    }

    /// Queues an ERROR of `status` answering `ask`, which holds no request.
    #[inline]
    fn refuse(&mut self, ask: &Ask, status: Status) -> GetOutcome {
        self.report.refused_by_status[status as usize - 1] += 1;
        self.queue_reply(Reply {
            table: None,
            peer: ask.session.peer,
            epoch: ask.session.epoch,
            request: ask.request,
            key: ask.fingerprint.key,
            terminal: Terminal::Error(status),
            first: false,
        });
        GetOutcome::Refused(status)
    }

    /// Records that request `id`'s read was admitted, with its first command submitted or waiting for a table slot.
    #[inline]
    pub fn read_started<C: Chunk, F>(&mut self, requests: &mut Requests<C, F>, id: RequestId) {
        if let Some(serve) = requests.serve_mut(id) {
            serve.commanded = 1;
            self.count_ending(serve);
        }
    }

    #[inline]
    fn count_ending<C>(&mut self, serve: &mut Serve<C>) {
        if !std::mem::replace(&mut serve.ending, true) {
            self.peer_gets[usize::from(serve.peer.0)].ending += 1;
        }
    }

    /// `admit_bytes` passes the egress shaping flag to `payload` and computes the DATA wire bound from the returned byte count capped at `metadata_cap + body_cap`. For shaped egress, admission requires the bound and the backlog ahead of it to drain `DEADLINE_MARGIN_US` ahead of the deadline, and refuses a request with at most that much time left. A bound at or below `FULL_FRAME` counts `unsent_short.0` plus the longer-read backlog up to one `FULL_FRAME` and one more for each [`SHORT_AHEAD`] requests that `unsent_short.1` counts; a larger bound counts all of `unsent`. Admission adds the bound to `unsent` and, for a bound at or below `FULL_FRAME`, to `unsent_short`. A missing serve record or a missed drain deadline returns `false` and preserves both sums. Only a deadline refusal increments `refused_deadline`.
    #[inline]
    pub(super) fn admit_bytes<C, F>(
        &mut self,
        requests: &mut Requests<C, F>,
        id: RequestId,
        payload: impl FnOnce(bool) -> u64,
        now_us: u64,
    ) -> bool {
        let Some(serve) = requests.serve_mut(id) else {
            return false;
        };
        let caps = serve.fingerprint;
        let served = u64::from(caps.metadata_cap) + u64::from(caps.body_cap);
        let rate = self.shaper.rate();
        let shaped = rate != Shaper::UNSHAPED;
        let bytes = unsent_bytes(payload(shaped).min(served), 0);
        let short = bytes <= FULL_FRAME;
        if shaped {
            let ahead = if short {
                let longer = self.unsent.saturating_sub(self.unsent_short.0);
                // The `ahead` estimate allows one `FULL_FRAME` of longer-read traffic up front and another per `SHORT_AHEAD` queued short frames, capped at `longer` bytes.
                let rounds = 1 + u64::from(self.unsent_short.1) / u64::from(SHORT_AHEAD);
                (self.unsent_short.0).saturating_add(longer.min(rounds * FULL_FRAME))
            } else {
                self.unsent
            };
            let owed = u128::from(ahead.saturating_add(bytes)) * 1_000_000;
            let left_us =
                (serve.deadline_us.saturating_sub(now_us)).saturating_sub(DEADLINE_MARGIN_US);
            if left_us == 0 || owed > u128::from(rate) * u128::from(left_us) {
                self.report.refused_deadline += 1;
                return false;
            }
        }
        serve.charged = bytes;
        self.unsent = self.unsent.saturating_add(bytes);
        if short {
            self.short_moved(0, bytes);
        }
        true
    }

    /// `from` and `to` must be the old and new unsent byte contributions of the same short request.
    #[inline]
    fn short_moved(&mut self, from: u64, to: u64) {
        let (bytes, frames) = self.unsent_short;
        self.unsent_short = (
            bytes.saturating_sub(from).saturating_add(to),
            (frames.saturating_sub(u32::from(from > 0))).saturating_add(u32::from(to > 0)),
        );
    }

    /// Records that request `id`'s parked wait ended in a read at `now_us`: empties the PARKED answer its peer's ring still queues for it, if any, and restarts its progress clock.
    #[inline]
    pub fn woke<C: Chunk, F>(&mut self, requests: &mut Requests<C, F>, id: RequestId, now_us: u64) {
        if let Some(serve) = requests.serve_mut(id) {
            serve.progress_us = now_us;
            let (peer, asked, key) = (serve.peer, serve.asked(), serve.fingerprint.key);
            self.clear_parked(peer, asked, &key);
        }
    }

    /// Ends request `id`, whose read was refused, with an ERROR of `status`.
    pub fn read_refused<C: Chunk, F>(
        &mut self,
        requests: &mut Requests<C, F>,
        id: RequestId,
        status: Status,
        now_us: u64,
    ) {
        self.end(requests, id, Some(status), now_us);
    }

    /// The peer and session epoch of request `id` while it is live.
    pub fn session_of<C, F>(
        &self,
        requests: &Requests<C, F>,
        id: RequestId,
    ) -> Option<(PeerId, u64)> {
        requests.serve(id).map(|serve| (serve.peer, serve.epoch))
    }

    /// Takes a verified chunk of request `id`: payload bytes `range` under `manifest`, whose windows' verified checksums are `window_crcs`, at most the core's `windows`.
    /// Returns whether the read should continue: false once the request ended, including by this manifest exceeding the GET's caps (`TooLarge`) or differing from the bound one (`IntegrityError`).
    #[inline]
    pub fn chunk<C: Chunk, F>(
        &mut self,
        requests: &mut Requests<C, F>,
        id: RequestId,
        manifest: Manifest,
        input: ChunkInput<'_, C>,
        now_us: u64,
    ) -> bool {
        let ChunkInput {
            range,
            chunk,
            window_crcs,
            body_crcs,
            digests,
            digest_valid,
        } = input;
        if !self.bind(requests, id, manifest, now_us) {
            return false;
        }
        let Some(serve) = requests.serve_mut(id) else {
            return false;
        };
        serve.commanded = serve.commanded.saturating_sub(1);
        if serve.ended {
            return false;
        }
        debug_assert!(
            window_crcs.len() <= self.windows,
            "a chunk spans at most the core's windows"
        );
        // The free row is the lowest of the slot's `rows` rows that no held chunk names.
        let first = u32::from(id.slot()) * self.rows as u32;
        let row = (first..first + self.rows as u32).find(|row| {
            !serve
                .held_chunks()
                .iter()
                .flatten()
                .any(|held| held.row == *row)
        });
        // The slots compact, so the first free slot follows the held ones.
        let free = usize::from(serve.held);
        match (
            serve.chunks.get_mut(free).filter(|slot| slot.is_none()),
            row,
        ) {
            (Some(free), Some(row)) => {
                let at = row as usize;
                self.window_crcs[at * self.windows..][..window_crcs.len()]
                    .copy_from_slice(window_crcs);
                let cached = digests.len().min(self.fragments);
                self.digests[at * self.fragments..][..cached].copy_from_slice(&digests[..cached]);
                self.digest_valid[at] = match cached {
                    0 => 0,
                    cached => digest_valid & (u64::MAX >> (u64::BITS as usize - cached)),
                };
                let handed = body_crcs.len().min(self.fragments);
                self.body_crcs[at * self.fragments..][..handed]
                    .copy_from_slice(&body_crcs[..handed]);
                self.body_crcs_held[at] = handed as u8;
                *free = Some(Held { range, chunk, row });
                serve.held += 1;
            }
            _ => debug_assert!(
                false,
                "a read holds at most a slot's rows of backing buffers"
            ),
        }
        if serve.answered_us != 0 && !serve.awaits_read() {
            self.end_read_wait(serve, now_us);
        }
        self.mark(id);
        true
    }

    #[inline]
    fn bind<C: Chunk, F>(
        &mut self,
        requests: &mut Requests<C, F>,
        id: RequestId,
        manifest: Manifest,
        now_us: u64,
    ) -> bool {
        let Some(serve) = requests.serve_mut(id) else {
            return false;
        };
        match serve.manifest {
            Some(bound) if bound == manifest => true,
            Some(_) => {
                // One read verifies one header, so a second manifest means the caller mixed reads.
                self.end(requests, id, Some(Status::IntegrityError), now_us);
                false
            }
            None => {
                let caps = serve.fingerprint;
                if manifest.metadata_len > caps.metadata_cap || manifest.body_len > caps.body_cap {
                    self.end(requests, id, Some(Status::TooLarge), now_us);
                    return false;
                }
                let charged_short = serve.unsent_short();
                serve.manifest = Some(manifest);
                if !serve.ended {
                    // The manifest's exact frames replace the bound the read was admitted with.
                    let exact = unsent_bytes(manifest.total(), 0);
                    self.unsent = (self.unsent.saturating_sub(serve.charged)).saturating_add(exact);
                    let exact_short = if manifest.count() <= 1 { exact } else { 0 };
                    self.short_moved(charged_short, exact_short);
                }
                if manifest.count() > 1 {
                    let slot = usize::from(id.slot());
                    self.long[slot / 64] |= 1 << (slot % 64);
                }
                self.mark(id);
                true
            }
        }
    }

    /// Takes the end of request `id`'s read; a completed read carries the manifest of its verified header.
    #[inline]
    pub fn read_done<C: Chunk, F>(
        &mut self,
        requests: &mut Requests<C, F>,
        id: RequestId,
        end: ReadEnd,
        now_us: u64,
    ) {
        if let ReadEnd::Complete(manifest) = end
            && !self.bind(requests, id, manifest, now_us)
        {
            return;
        }
        let Some(serve) = requests.serve_mut(id) else {
            return;
        };
        serve.commanded = 0;
        if serve.ended {
            return;
        }
        match end {
            ReadEnd::Complete(_) => {
                serve.read_complete = true;
                self.end_read_wait(serve, now_us);
                if serve.awaits_empty() {
                    serve.empty_due = true;
                    serve.disarmed = true;
                }
                self.mark(id);
            }
            ReadEnd::Failed(status) => self.end(requests, id, Some(status), now_us),
        }
    }

    /// Whether request `id` may have its read's next command granted: it is live with its read unfinished and fewer than the core's `commands` commands outstanding or granted, and its retained chunks and those commands' buffers stay within [`BUFFERS_PER_READ`] plus one per command beyond the first.
    ///
    /// The bound counts buffers alone, so the commands ahead read while the client drains the chunks already delivered, their bytes waiting in the request's own buffers until the grant reaches them: the device latency of the next commands overlaps the client's receipt however short its window. The client's receipt paces the read, since each chunk it releases frees the buffer of one more command.
    #[inline]
    pub fn wants_grant<C: Chunk, F>(&self, requests: &Requests<C, F>, id: RequestId) -> bool {
        let Some(serve) = requests.serve(id) else {
            return false;
        };
        let commanded = u32::from(serve.commanded);
        let held = u32::from(serve.held);
        let buffers = BUFFERS_PER_READ + u32::from(self.commands) - 1;
        !serve.ended
            && !serve.read_complete
            && commanded < u32::from(self.commands)
            && held + commanded < buffers
    }

    /// Takes an admitted ACK at `now_us`: it moves the live request it names, or draws the cached terminal of an ended one as the module's invariant on a cached terminal states, or counts as stale. A repeated ACK of a live request, one the request accepts that moves neither its receipt base nor its grant, is no progress: it restarts neither the request's wait nor its retry count, and its mask can still queue a round of hole resends.
    ///
    /// Returns the live request's table handle for such a repeated ACK and `None` for every other ACK. The owner passes the handle to [`answer_read`](Self::answer_read), which can queue a PARKED answer while that request waits on its read.
    #[inline]
    pub fn ack<C: Chunk, F>(
        &mut self,
        requests: &mut Requests<C, F>,
        session: Admitted,
        header: &Header,
        now_us: u64,
    ) -> Option<RequestId> {
        let id = RequestId::from_wire(header.request);
        let Route::Same { active, cached } = requests.route(session.peer, id, Operation::Get)
        else {
            self.report.stale_acks += 1;
            return None;
        };
        let live = active.and_then(|table| {
            requests
                .serve_mut(table)
                .filter(|serve| !serve.ended && serve.epoch == session.epoch)
                .map(|serve| (table, serve))
        });
        let Some((table, serve)) = live else {
            // A repeated final ACK for an ended request counts as a replay.
            if let Some(Outcome::Get(row)) =
                cached.and_then(|row| row.current(session.epoch, now_us))
                && match row.terminal {
                    Terminal::Complete(manifest) => {
                        matches_manifest(header, &manifest, &row.fingerprint.key)
                            && header.index == manifest.count()
                    }
                    Terminal::Error(_) => {
                        header.key == row.fingerprint.key
                            && !active
                                .and_then(|table| requests.serve(table))
                                .is_some_and(|serve| serve.error_due.is_some())
                            && self
                                .queued_at(
                                    session.peer,
                                    session.epoch,
                                    header.request,
                                    &header.key,
                                    |terminal| matches!(terminal, Terminal::Error(_)),
                                )
                                .is_none()
                    }
                    _ => false,
                }
            {
                self.report.replays += 1;
                if matches!(row.terminal, Terminal::Error(_)) {
                    self.queue_reply(Reply {
                        table: active,
                        peer: session.peer,
                        epoch: session.epoch,
                        request: header.request,
                        key: header.key,
                        terminal: row.terminal,
                        first: false,
                    });
                }
            } else {
                self.report.stale_acks += 1;
            }
            return None;
        };
        let report = &mut self.report;
        let window = session.caps.window;
        let Some(manifest) = serve.manifest else {
            report.stale_acks += 1;
            return None;
        };
        // One past the highest fragment the mask shows held; the base itself when the mask is empty.
        let reported = if header.offset == 0 {
            header.index
        } else {
            header
                .index
                .saturating_add(u64::BITS - header.offset.leading_zeros() + 1)
        };
        let accepted = matches_manifest(header, &manifest, &serve.fingerprint.key)
            && header.index >= serve.base
            && reported <= serve.next
            && header.grant >= serve.granted
            && u64::from(header.grant) <= u64::from(header.index) + u64::from(window)
            && (manifest.count() > 0 || serve.empty_sent());
        if !accepted {
            report.stale_acks += 1;
            return None;
        }
        let progressed = header.index > serve.base || header.grant > serve.granted;
        // Progress at a time earlier than the last, or after retries that lengthened the wait, moves the retry earlier, possibly before the current due time, so the due time is lowered to it.
        let earlier = progressed && (now_us < serve.progress_us || serve.attempts > 0);
        if serve.holes != 0 {
            serve.holes = shift_holes(serve.holes, header.index - serve.base);
        }
        if header.index > serve.base {
            serve.hole_rounds = 0;
        }
        serve.base = header.index;
        serve.granted = header.grant;
        serve.resend = serve.resend.max(serve.base);
        if progressed {
            serve.progress_us = now_us;
            serve.attempts = 0;
        }
        let guard = HOLE_GUARD_US << serve.hole_rounds;
        if reported > serve.base && now_us >= serve.holes_at_us.saturating_add(guard) {
            serve.holes = holes_below(header.offset, reported - serve.base);
            serve.holes_at_us = now_us;
            serve.hole_rounds = (serve.hole_rounds + 1).min(HOLE_GUARD_DOUBLINGS);
        }
        let holding = serve.reap();
        let received = serve.base == manifest.count();
        self.mark(table);
        self.set_holding(usize::from(table.slot()), holding);
        if received {
            // The ACK confirms receipt of every fragment. Since the server stages the last fragment only after the read completes, this ACK also establishes request completion.
            self.report.completed += 1;
            self.end_silently(requests, table, Terminal::Complete(manifest), now_us);
            unbind_sent(requests, table);
            return None;
        }
        if earlier {
            self.arm(table, now_us.saturating_add(self.config.retry_us));
        }
        (!progressed).then_some(table)
    }

    pub(super) fn answer_read<C: Chunk, F>(
        &mut self,
        requests: &mut Requests<C, F>,
        id: RequestId,
        now_us: u64,
    ) -> Option<Answer> {
        let serve = requests.serve_mut(id)?;
        let due = (serve.progress_us.max(serve.answered_us)).saturating_add(READ_ANSWER_US);
        #[cfg(test)]
        let due = if super::parked::planted(super::parked::Plant::AnswerUnspaced) {
            0
        } else {
            due
        };
        if now_us < due || now_us >= serve.deadline_us || !serve.awaits_read() {
            return None;
        }
        let (peer, asked, key) = (serve.peer, serve.asked(), serve.fingerprint.key);
        let answer = self.queue_answer(peer, asked, key, Terminal::Reading);
        if answer == Answer::Queued {
            serve.answered_us = now_us;
        }
        Some(answer)
    }

    #[inline]
    fn end_read_wait<C>(&mut self, serve: &mut Serve<C>, now_us: u64) {
        if serve.answered_us == 0 {
            return;
        }
        let key = serve.fingerprint.key;
        self.clear_parked(serve.peer, serve.asked(), &key);
        if serve.answered_us >= serve.progress_us {
            serve.progress_us = now_us;
        }
        serve.answered_us = 0;
    }

    /// Sets or clears table slot `slot`'s holding bit.
    #[inline]
    fn set_holding(&mut self, slot: usize, holding: bool) {
        let (word, bit) = (&mut self.holding[slot / 64], 1 << (slot % 64));
        if (*word & bit != 0) != holding {
            *word ^= bit;
            if holding {
                self.holders += 1;
            } else {
                self.holders -= 1;
            }
        }
    }

    /// Drops the passed and ended chunks whose last device reference returned, visiting only requests that hold one, and returns how many requests stopped holding. A request whose chunk dropped may take its read's next command, and an ended one may then drain, with no further ACK.
    /// The scan stops after the last holding request, so a reap with no holder reads only the holder count.
    #[inline]
    pub fn reap<C: Chunk, F>(&mut self, requests: &mut Requests<C, F>) -> u32 {
        if self.holders == 0 {
            return 0;
        }
        self.reap_holders(requests)
    }

    /// Keeping the scan out of line lets [`reap`](Self::reap) handle `self.holders == 0` with only a count check.
    #[inline(never)]
    fn reap_holders<C: Chunk, F>(&mut self, requests: &mut Requests<C, F>) -> u32 {
        let mut reaped = 0;
        let mut left = self.holders;
        let mut word = 0;
        while left > 0
            && let Some(&bits) = self.holding.get(word)
        {
            let mut bits = bits;
            while bits != 0 {
                let bit = bits.isolate_lowest_one();
                bits ^= bit;
                left -= 1;
                let slot = word as u32 * u64::BITS + bit.trailing_zeros();
                let held = requests
                    .live_serve(slot)
                    .is_some_and(|(_, serve)| serve.reap());
                if !held {
                    self.holding[word] ^= bit;
                    self.holders -= 1;
                    reaped += 1;
                }
            }
            word += 1;
        }
        reaped
    }

    /// A CANCEL with a matching key ends the session's live request, caches the CANCEL's status, and drops the request's pending ERROR.
    /// A matching CANCEL frees the wire slot for another GET while the cancelled request's record drains.
    /// The CANCEL also clears the queued replies of its session on the peer's ring for its wire ID and key. A CANCEL with a different key leaves the live request running, and a GET of its wire ID that waits for a place waiting.
    /// A CANCEL on a fresh identity settles the identity, so a later GET for it is dropped.
    pub fn cancel<C: Chunk, F>(
        &mut self,
        requests: &mut Requests<C, F>,
        session: Admitted,
        header: &Header,
        now_us: u64,
    ) {
        let id = RequestId::from_wire(header.request);
        let active = match requests.route(session.peer, id, Operation::Get) {
            Route::Same { active, .. } => active,
            Route::Fresh => {
                let same = |ask: &&Ask| ask.request == header.request;
                let waiting = self.waiter(session.peer, id.slot()).filter(same);
                if waiting.is_some_and(|ask| ask.fingerprint.key != header.key) {
                    return;
                }
                requests.settle(session.peer, id, None);
                self.leave(session.peer, id, true);
                return;
            }
            Route::Outside | Route::Older | Route::WrongOperation => return,
        };
        if let Some(table) = active
            && requests.serve(table).is_some_and(|serve| {
                serve.epoch == session.epoch && serve.fingerprint.key == header.key
            })
        {
            let status = Status::from_wire(header.status).unwrap_or(Status::Cancelled);
            self.end_silently(requests, table, Terminal::Error(status), now_us);
            unbind_sent(requests, table);
        }
        self.clear_replies(session.peer, session.epoch, header.request, &header.key);
    }

    /// Ends the GET that `peer`'s wire slot binds when `wire` is fresh for the slot, counts it in [`ServeReport::superseded`], and clears its pending ERROR and its queued replies. The ended record drains until its release.
    pub(super) fn supersede<C: Chunk, F>(
        &mut self,
        requests: &mut Requests<C, F>,
        peer: PeerId,
        wire: RequestId,
        now_us: u64,
    ) -> bool {
        self.leave(peer, wire, false);
        let Some(id) = requests.supersede(peer, wire) else {
            return false;
        };
        let Some(serve) = requests.serve(id) else {
            return false;
        };
        let (epoch, request, key) = (serve.epoch, serve.request, serve.fingerprint.key);
        let whole = serve
            .manifest
            .is_some_and(|manifest| manifest.count() > 0 && serve.next == manifest.count());
        self.report.superseded += u64::from(!serve.ended);
        self.report.superseded_whole += u64::from(!serve.ended && whole);
        // `requests.supersede` releases the binding, so `end_silently` preserves the slot's row for the next admission.
        self.end_silently(requests, id, Terminal::Error(Status::Cancelled), now_us);
        self.clear_replies(peer, epoch, request, &key);
        true
    }

    /// Empties the replies `peer`'s ring queues under session `epoch` for wire request `request` and `key`, an INVALIDATED excepted; a reply queued under another session stays.
    fn clear_replies(&mut self, peer: PeerId, epoch: u64, request: u64, key: &[u8; 32]) {
        let queued = (self.reply_heads.get(usize::from(peer.0))).map_or(0, |&(_, len)| len);
        let Some(ring) = Self::of_peer(&mut self.replies, peer, self.config.replies) else {
            return;
        };
        if queued == 0 {
            debug_assert!(
                ring.iter().all(Option::is_none),
                "a ring whose count is zero is empty between polls"
            );
            return;
        }
        for entry in ring {
            if let Some(reply) = entry.filter(|reply| {
                reply.epoch == epoch
                    && reply.request == request
                    && reply.key == *key
                    && !matches!(reply.terminal, Terminal::Invalidated(..))
            }) {
                self.put_results -= u32::from(reply.first);
                *entry = None;
            }
        }
    }

    /// Ends request `id` logically: sends stop except a queued ERROR of `status`, chunks drop, the PARKED answer its peer's ring still queues for it is emptied, and the request drains.
    fn end<C: Chunk, F>(
        &mut self,
        requests: &mut Requests<C, F>,
        id: RequestId,
        status: Option<Status>,
        now_us: u64,
    ) {
        let Some(serve) = requests.serve_mut(id) else {
            return;
        };
        if serve.ended {
            return;
        }
        serve.error_due = status;
        let (peer, asked, key) = (serve.peer, serve.asked(), serve.fingerprint.key);
        self.clear_parked(peer, asked, &key);
        let terminal = Terminal::Error(status.unwrap_or(Status::Cancelled));
        self.mark(id);
        self.finish(requests, id, terminal, now_us);
    }

    /// Ends a live request `id` with `terminal` cached and no frame left to send; for a request that ended earlier, drops its pending ERROR and keeps its cached terminal.
    fn end_silently<C: Chunk, F>(
        &mut self,
        requests: &mut Requests<C, F>,
        id: RequestId,
        terminal: Terminal,
        now_us: u64,
    ) {
        let Some(serve) = requests.serve_mut(id) else {
            return;
        };
        serve.error_due = None;
        self.release_due = true;
        if !serve.ended {
            self.finish(requests, id, terminal, now_us);
        }
    }

    /// Marks request `id` ended with `terminal` retained on its wire slot.
    fn finish<C: Chunk, F>(
        &mut self,
        requests: &mut Requests<C, F>,
        id: RequestId,
        terminal: Terminal,
        now_us: u64,
    ) {
        let linger = self.config.linger_us;
        let Some(serve) = requests.serve_mut(id) else {
            return;
        };
        self.ended_since_scan = true;
        self.unsent = self.unsent.saturating_sub(serve.unsent());
        self.short_moved(serve.unsent_short(), 0);
        serve.ended = true;
        self.count_ending(serve);
        // Ending clears `disarmed`. Nothing reads the flag of an ended request: a manifest bound after the end sets it again and arms nothing, so the due time stays at `u64::MAX`.
        serve.disarmed = false;
        serve.empty_due = false;
        self.egress_need = 0;
        if self
            .open_burst
            .is_some_and(|(slot, _)| slot == u32::from(id.slot()))
        {
            self.open_burst = None;
        }
        // Chunks a device still reads stay until their last reference returns; `reap` drops them.
        let holding = serve.reap();
        let (peer, wire) = (serve.peer, RequestId::from_wire(serve.request));
        let cached = Cached {
            epoch: serve.epoch,
            expires_us: serve.deadline_us.max(now_us).saturating_add(linger),
            outcome: Outcome::Get(GetRow {
                fingerprint: serve.fingerprint,
                terminal,
            }),
        };
        requests.begin_drain(id);
        requests.retain(peer, wire.slot(), id, cached);
        let slot = usize::from(id.slot());
        // An ended request's due time is `u64::MAX`, so timer scans pass over it.
        self.due[slot] = u64::MAX;
        self.rested.unlink(u32::from(id.slot()));
        self.ended[slot / 64] |= 1 << (slot % 64);
        self.set_holding(usize::from(id.slot()), holding);
    }

    /// Lowers request `id`'s due time, and the tick bound, to at most `at_us`.
    /// Admission, a duplicate's tightened deadline, an ACK whose progress moves the retry earlier, and a frame whose first send opens a wait on a receipt call this.
    #[inline]
    fn arm(&mut self, id: RequestId, at_us: u64) {
        self.tick_due_us = self.tick_due_us.min(at_us);
        let due = &mut self.due[usize::from(id.slot())];
        *due = (*due).min(at_us);
    }

    /// Starts request `id`'s wait on a receipt at `now_us`, the time of the poll whose sent prefix holds the frame that opens the wait. The progress time keeps the later of itself and `now_us`, so the wait starts no earlier than the chunk or the receipt that wrote the time last. The retry is armed through [`arm`](Self::arm)'s minimum, which leaves the due time of a request that was armed already.
    #[inline]
    fn open_wait<C>(&mut self, id: RequestId, serve: &mut Serve<C>, now_us: u64) {
        serve.progress_us = serve.progress_us.max(now_us);
        serve.disarmed = false;
        let retry_at = serve.retry_from_progress(self.config.retry_us);
        self.arm(id, retry_at);
    }

    /// Advances timers at `now_us`: deadlines end requests `TimedOut`, and stalled requests retry from their base or end after their last attempt; a cached terminal past its horizon is ignored where it is read.
    /// A tick before the bound returns at once.
    #[inline]
    pub fn tick<C: Chunk, F>(&mut self, requests: &mut Requests<C, F>, now_us: u64) {
        debug_assert_eq!(requests.table().slots() as usize, self.due.len());
        self.release_due = true;
        if now_us >= self.tick_due_us {
            self.expire(requests, now_us);
        }
    }

    /// Ends or retries every request whose deadline or retry is due at `now_us`, sets each visited request's next due time, and sets the tick bound to the earliest due time.
    fn expire<C: Chunk, F>(&mut self, requests: &mut Requests<C, F>, now_us: u64) {
        let (retry_us, attempts) = (self.config.retry_us, self.config.attempts);
        let end = requests.table().high_water() as usize;
        let mut from = 0;
        // A request whose due time is later than `now_us` has neither its deadline nor its retry due.
        while let Some(slot) = next_due(&self.due[..end], from, now_us) {
            from = slot + 1;
            let Some((id, serve)) = requests.live_serve(slot as u32) else {
                continue;
            };
            if now_us >= serve.deadline_us {
                self.end(requests, id, Some(Status::TimedOut), now_us);
                continue;
            }
            let retried = serve.retry_at(retry_us).is_some_and(|at| now_us >= at);
            if retried {
                if serve.attempts >= attempts {
                    self.end(requests, id, Some(Status::TimedOut), now_us);
                    continue;
                }
                let first = serve.attempts == 0;
                serve.attempts += 1;
                serve.progress_us = now_us;
                serve.empty_due |= serve.awaits_empty();
                serve.resend = if first {
                    serve.next.saturating_sub(1).max(serve.base)
                } else {
                    serve.base
                };
                serve.holes = 0;
                self.report.retries += 1;
            }
            // A request waiting on nothing keeps its retry from its progress time in the due time until that passes, then disarms.
            let retry_at = serve.retry_from_progress(retry_us);
            self.due[slot] = match serve.retry_at(retry_us) {
                Some(at) => serve.deadline_us.min(at),
                None if retry_at > now_us => serve.deadline_us.min(retry_at),
                None => {
                    serve.disarmed = true;
                    serve.deadline_us
                }
            };
            if retried {
                self.mark(id);
            }
        }
        self.tick_due_us = self.due[..end].iter().copied().fold(u64::MAX, u64::min);
    }

    /// `drained` receives namespace table handles; `true` permits freeing that
    /// request's table slot and peer share. The wire watermark and cached outcome stay,
    /// unless a generation was settled while the request held the binding: the binding's
    /// unbind at a sent terminal, or this release when the request is still bound, raises
    /// the watermark to it and drops the cached outcome.
    /// The scan visits ended slots with clear holding bits in slot order; an ended
    /// request retains chunks exactly while its holding bit is set.
    pub fn release_drained<C: Chunk, F>(
        &mut self,
        requests: &mut Requests<C, F>,
        now_us: u64,
        mut drained: impl FnMut(RequestId) -> bool,
    ) -> u32 {
        let mut released = 0;
        let mut waiters = 0;
        loop {
            if requests.census().draining != 0 {
                released += self.release_ended(requests, now_us, &mut drained);
            }
            if self.waiters == waiters || !self.give_up_for_waiting(requests, now_us) {
                return released;
            }
            waiters = self.waiters;
        }
    }

    #[inline(never)]
    fn give_up_for_waiting<C: Chunk, F>(
        &mut self,
        requests: &mut Requests<C, F>,
        now_us: u64,
    ) -> bool {
        if !std::mem::take(&mut self.offered) {
            return false;
        }
        let (own, met) = (self.get_places, std::cell::Cell::new(false));
        let gave = self.give_up_first(requests, now_us, |_, gets| {
            let offers = gets.waiting > 0 || gets.live > own;
            met.set(met.get() || offers);
            offers
        });
        self.offered = met.get();
        gave
    }

    #[inline]
    fn release_ended<C: Chunk, F>(
        &mut self,
        requests: &mut Requests<C, F>,
        now_us: u64,
        drained: &mut impl FnMut(RequestId) -> bool,
    ) -> u32 {
        let mut released = 0;
        let mut from = 0;
        while let Some(slot) = next_clear_of(&self.ended, &self.holding, from) {
            from = slot + 1;
            let Some(id) = requests.table().live_id(slot) else {
                continue;
            };
            let Some(serve) = requests.serve(id) else {
                continue;
            };
            if serve.error_due.is_some() || serve.held != 0 {
                continue;
            }
            let (peer, wire) = (serve.peer, RequestId::from_wire(serve.request));
            if !drained(id) {
                continue;
            }
            if requests.release(id, peer, wire.slot()) {
                self.gets -= 1;
                let gets = &mut self.peer_gets[usize::from(peer.0)];
                gets.live -= 1;
                gets.ending -= 1;
                let common = gets.live >= self.get_places;
                #[cfg(test)]
                let common = common && !super::parked::planted(super::parked::Plant::CommonKept);
                self.common_held -= u32::from(common);
                self.unmark(slot);
                let at = slot as usize;
                self.ended[at / 64] &= !(1 << (at % 64));
                self.long[at / 64] &= !(1 << (at % 64));
                released += 1;
                if self.waiters != 0 {
                    self.admit_waiting(requests, peer, now_us);
                }
            }
        }
        released
    }

    /// Ends `peer`'s GETs and clears their pending ERRORs and queued replies.
    /// Each ended GET frees its wire slot while its record drains.
    pub(super) fn retire_peer<C: Chunk, F>(
        &mut self,
        requests: &mut Requests<C, F>,
        peer: PeerId,
        now_us: u64,
    ) {
        for slot in 0..requests.table().high_water() {
            if let Some(id) = requests.table().live_id(slot)
                && requests.table().peer(id) == Some(peer)
            {
                self.end_silently(
                    requests,
                    id,
                    Terminal::Error(Status::SessionMismatch),
                    now_us,
                );
                unbind_sent(requests, id);
            }
        }
        if let Some(row) = self.cell(peer, 0) {
            for at in row..row + self.config.slots as usize {
                if self.waiting[at].is_some() {
                    self.take_waiting(at);
                }
            }
        }
        if let Some(ring) = Self::of_peer(&mut self.replies, peer, self.config.replies) {
            let first = ring.iter().flatten().filter(|reply| reply.first).count();
            self.put_results -= first as u32;
            ring.fill(None);
            let (_, len) = self.reply_heads[usize::from(peer.0)];
            self.queued -= len;
            self.reply_heads[usize::from(peer.0)] = (0, 0);
            self.turns[usize::from(peer.0)] = 0;
            self.reply_busy[usize::from(peer.0) / 64] &= !(1 << (peer.0 % 64));
        }
    }

    /// When `queued` and `ready_count` are both zero, `quiet` returns `true` and gives replies priority on the next poll.
    #[inline]
    pub(super) fn quiet(&mut self) -> bool {
        let quiet = self.queued == 0 && self.ready_count == 0;
        self.replies_first |= quiet;
        quiet
    }

    /// Sends one batch through `send` at `now_us`, capped by `budget` and the batch size. A round stages at most one reply per ready peer and up to `DATA_BURST` frames per visited request, and a request's pending ERROR stages ahead of its next DATA fragment. Replies stage first unless the previous poll left requests waiting, which holds when the shaper refused its data round before the round staged a frame, when its replies-first batch filled `budget` while a request was marked ready, when `send` took a nonempty prefix of replies alone from a batch that held no answer and left a request frame unsent, or when `send` left unsent a request frame that had staged behind the token of an answer that left or on the turn its peer owed a request frame; requests then stage first, replies spending only the bytes above a refused frame's need, and the poll after them returns to replies first unless the shaper refused their round or `send` left such a frame again. A `budget` of 0 stages nothing and keeps the staging order.
    /// For a nonempty batch, the poll calls `send` once. `send` returns the length of the accepted prefix. The poll restores the remaining frames for the next poll and returns that length.
    pub fn poll<'a, C, F>(
        &mut self,
        requests: &mut Requests<C, F>,
        now_us: u64,
        budget: usize,
        send: impl FnOnce(&mut Handed<'_, 'a, C, F>) -> usize,
    ) -> usize
    where
        C: Retained<'a>,
    {
        debug_assert_eq!(requests.table().slots() as usize, self.due.len());
        self.staged.clear();
        let budget = budget.min(self.staged.capacity());
        // A poll without a send leaves the staging order to the next poll that has one.
        if budget == 0 {
            return 0;
        }
        let requests_wait = if self.replies_first {
            self.stage_replies(now_us, budget, true);
            // Replies that fill the batch leave a ready request no send, so it stages first next poll.
            let crowded = self.staged.len() >= budget && self.ready_count > 0;
            self.stage_requests(requests, now_us, budget) || crowded
        } else {
            let requests_wait = self.stage_requests(requests, now_us, budget);
            self.stage_replies(now_us, budget, true);
            requests_wait
        };
        self.replies_first = !requests_wait;
        if self.staged.is_empty() {
            return 0;
        }
        let taken = {
            let mut frames = Handed {
                requests,
                replies: &self.replies,
                staged: &self.staged,
                at: 0,
                chunk: None,
                arena: PhantomData,
            };
            send(&mut frames).min(self.staged.len())
        };
        self.settle(requests, taken, now_us);
        taken
    }

    /// `poll_replies` preserves [`poll`](Self::poll)'s staging order: on a replies-first round, it offers `send` up to `budget` queued replies; on a requests-first round, it returns `0`.
    pub fn poll_replies<'a, C, F>(
        &mut self,
        requests: &mut Requests<C, F>,
        now_us: u64,
        budget: usize,
        send: impl FnOnce(&mut Handed<'_, 'a, C, F>) -> usize,
    ) -> usize
    where
        C: Retained<'a>,
    {
        self.staged.clear();
        let budget = budget.min(self.staged.capacity());
        if budget == 0 || self.queued == 0 || !self.replies_first {
            return 0;
        }
        self.stage_replies(now_us, budget, false);
        if self.staged.is_empty() {
            return 0;
        }
        let taken = {
            let mut frames = Handed {
                requests,
                replies: &self.replies,
                staged: &self.staged,
                at: 0,
                chunk: None,
                arena: PhantomData,
            };
            send(&mut frames).min(self.staged.len())
        };
        self.settle(requests, taken, now_us);
        taken
    }

    /// Stages each peer's oldest reply, one per peer per round while its pacer has a token, until `budget` frames are staged, one round stages none, or the shaper throttles a reply; the next poll then starts at the throttled peer. The rounds also end where the cursor comes back to the first peer whose PARKED answer stood aside, so no reply staged behind that answer brings a round back to it ahead of the poll's request frames; each other peer stages one reply at most behind that answer in the poll. `round` says whether the poll has a request round: a poll of replies alone has none in which a request frame could take the token the answer stood aside for, so the frame stays owed there for the next poll that has one.
    #[inline(always)]
    fn stage_replies(&mut self, now_us: u64, budget: usize, round: bool) {
        let peers = self.reply_heads.len() as u16;
        // Visits since the round last staged or passed an entry, counting the peers with an empty ring that the round steps over; a round ends after `peers` such visits.
        let mut idle = 0;
        let mut aside = None;
        // One reply per ready peer per round, so a peer out of pacing tokens holds back only its own replies.
        while self.staged.len() < budget && self.queued > 0 && idle < peers {
            let mut peer = self.reply_cursor;
            if self.reply_heads[usize::from(peer)].1 == 0 {
                // A positive `queued` guarantees a peer with a queued entry; visits before the next such peer stage zero frames.
                let busy = self.next_busy(peer);
                let (from, to, all) = (u32::from(peer), u32::from(busy), u32::from(peers));
                let skipped = if to > from {
                    to - from
                } else {
                    to + all - from
                };
                let left = all - u32::from(idle);
                if skipped >= left {
                    // The round's last `peers` visits staged nothing, so the cursor goes back to the peer where those visits began.
                    self.reply_cursor = ((from + left) % all) as u16;
                    break;
                }
                idle += skipped as u16;
                peer = busy;
            }
            if aside == Some(peer) {
                break;
            }
            self.reply_cursor = if peer + 1 >= peers { 0 } else { peer + 1 };
            match self.stage_reply(peer, now_us, round) {
                Step::Sent | Step::Last | Step::Passed => idle = 0,
                Step::Idle | Step::Paced => idle += 1,
                Step::Aside => {
                    idle += 1;
                    aside = aside.or(Some(peer));
                }
                Step::Throttled => {
                    // This visit staged nothing, so the next poll starts here.
                    self.reply_cursor = peer;
                    break;
                }
            }
        }
    }

    /// The shaper ends the round before any visit while its bucket holds fewer bytes than it last refused the cursor's request. With no request marked ready, the round stages nothing and preserves the cursor and `open_burst`.
    /// Returns whether the shaper ended the round before it staged a frame.
    #[inline(always)]
    fn stage_requests<C: Chunk, F>(
        &mut self,
        requests: &mut Requests<C, F>,
        now_us: u64,
        budget: usize,
    ) -> bool {
        if self.ahead.1 > 0 && self.ready_count > 0 {
            self.visit_short(requests, now_us, budget, self.ahead.2);
        }
        if !self.shaper.ready(now_us, self.egress_need) {
            return true;
        }
        self.egress_need = 0;
        if self.ready_count == 0 {
            return false;
        }
        self.visit_ready(requests, now_us, budget)
    }

    /// When a ready request has its `long` bit set, the short-request pass stages frames from ready requests with `long` clear in table-slot order starting at `ahead.0`. Each staged frame decrements `ahead.1` by one. The pass stops when `ahead.1` reaches zero or `staged.len()` reaches `budget`. `owed` says whether a frame of this pass that the send leaves puts the count back: where the pass runs behind a longer read's frame of the batch, and where an earlier poll left it owed.
    fn visit_short<C: Chunk, F>(
        &mut self,
        requests: &mut Requests<C, F>,
        now_us: u64,
        budget: usize,
        owed: bool,
    ) {
        let waits = |(ready, long): (&u64, &u64)| ready & long != 0;
        if !self.ready.iter().zip(&self.long).any(waits) {
            return;
        }
        let slots = requests.table().slots();
        let start = self.ahead.0;
        let (mut from, mut wrapped) = (start, false);
        while self.ahead.1 > 0 && self.staged.len() < budget {
            let slot = match next_clear_of(&self.ready, &self.long, from) {
                Some(slot) if !wrapped || slot < start => slot,
                None if !wrapped => {
                    (from, wrapped) = (0, true);
                    continue;
                }
                _ => break,
            };
            from = slot + 1;
            let (mut burst, mut passed) = (0, false);
            while self.ahead.1 > 0 && self.staged.len() < budget {
                let need = self.egress_need;
                match self.stage_one(requests, slot, burst, now_us) {
                    step @ (Step::Sent | Step::Last) => {
                        burst += 1;
                        self.ahead.1 -= 1;
                        if let Some(frame) = self.staged.last_mut() {
                            frame.ahead = Some(if owed { self.ahead.1 + 1 } else { 0 });
                        }
                        if matches!(step, Step::Last) {
                            self.unmark(slot);
                            passed = true;
                            break;
                        }
                    }
                    Step::Idle | Step::Passed | Step::Aside => {
                        self.unmark(slot);
                        passed = true;
                        break;
                    }
                    Step::Paced => {
                        passed = true;
                        break;
                    }
                    Step::Throttled => {
                        self.egress_need = need;
                        break;
                    }
                }
            }
            if !passed {
                self.ahead.0 = slot;
                break;
            }
            self.ahead.0 = if slot + 1 == slots { 0 } else { slot + 1 };
        }
    }

    /// Each visit stages up to [`DATA_BURST`] frames for a ready request, starting at the cursor. On a shaped core, [`visit_short`](Self::visit_short) runs behind each frame the round stages for a request whose `long` bit is set. The round ends when `budget` frames are staged, when every ready request has staged its last frame or waits on its peer's pacer for this round, or when the shaper throttles a frame. Throttling saves the visit's staged-frame count in `open_burst` and positions the next poll at the throttled slot. The round's first visit continues `open_burst` if the visit reaches that burst's slot.
    /// Returns whether the shaper ended the round before it staged a frame.
    fn visit_ready<C: Chunk, F>(
        &mut self,
        requests: &mut Requests<C, F>,
        now_us: u64,
        budget: usize,
    ) -> bool {
        let staged_before = self.staged.len();
        // Moving a paced slot's ready bit to `deferred` limits the slot to one visit per round at `now_us`; `restore` makes it eligible for the next poll.
        let mut moved: Option<(usize, usize)> = None;
        let mut throttled = false;
        let slots = requests.table().slots();
        let mut open = self.open_burst.take();
        // Pacing tokens, shaper bytes, and ready frames arrive only between polls, so an empty `visit_short` pass skips further short passes for the round.
        let mut pass = self.shaper.rate() != Shaper::UNSHAPED;
        'round: while self.staged.len() < budget && self.ready_count > 0 {
            let Some(slot) = self.next_ready(self.cursor) else {
                break;
            };
            let resumed = match open.take() {
                Some((at, sent)) if at == slot => sent,
                _ => 0,
            };
            let found = self.cursor;
            self.cursor = if slot + 1 == slots { 0 } else { slot + 1 };
            let long = self.long[slot as usize / 64] & (1 << (slot % 64)) != 0;
            let mut burst = resumed;
            while usize::from(burst) < DATA_BURST && self.staged.len() < budget {
                if long && !pass {
                    let room = (DATA_BURST - usize::from(burst)).min(budget - self.staged.len());
                    let ran = self.stage_run(requests, slot, (burst, room), now_us);
                    if ran > 0 {
                        burst += ran;
                        (self.ahead.1, self.ahead.2) = (SHORT_AHEAD, false);
                        continue;
                    }
                }
                match self.stage_one(requests, slot, burst, now_us) {
                    step @ (Step::Sent | Step::Last) => {
                        burst += 1;
                        if long {
                            (self.ahead.1, self.ahead.2) = (SHORT_AHEAD, false);
                            if pass {
                                let before = self.staged.len();
                                self.visit_short(requests, now_us, budget, true);
                                pass = self.staged.len() > before;
                            }
                        }
                        if matches!(step, Step::Last) {
                            self.unmark(slot);
                            break;
                        }
                    }
                    Step::Throttled => {
                        // Throttling preserves the request's turn and accumulated burst count across polls.
                        self.cursor = slot;
                        self.open_burst = Some((slot, burst));
                        throttled = true;
                        break 'round;
                    }
                    Step::Idle | Step::Passed | Step::Aside => {
                        self.unmark(slot);
                        break;
                    }
                    Step::Paced => {
                        if burst == resumed {
                            // A visit that staged nothing leaves the cursor where it found it, so the request keeps its turn.
                            self.cursor = found;
                            if resumed > 0 {
                                self.open_burst = Some((slot, resumed));
                            }
                        }
                        let word = self.defer(slot);
                        moved =
                            Some(moved.map_or((word, word), |(low, high)| {
                                (low.min(word), high.max(word))
                            }));
                        break;
                    }
                }
            }
        }
        if let Some((low, high)) = moved {
            self.restore(low..=high);
        }
        if open.is_some() {
            self.open_burst = open;
        }
        // With shaping enabled, `ahead.1` carries the short-request pass's frame count into the next poll, so a short read leads the next batch whether the shaper or the batch size ended this round.
        if self.shaper.rate() == Shaper::UNSHAPED {
            self.ahead.1 = 0;
        }
        throttled && self.staged.len() == staged_before
    }

    /// The first `taken` frames form the accepted prefix. `settle` restores the remaining frames for retry, and the pacing turn of each one's peer goes back with it. An answer among them puts the turn back as it stood ahead of its staging, so an answer that the send left earns no request frame a turn; a debt behind an answer that took a token, in the prefix the send took or in an earlier poll, stands, and a reply of another kind leaves the turn as it stands. A request frame among them that staged behind the token of an answer that left, or on the turn its peer was owed, is owed the peer's next token and has the next poll stage requests first; one that staged behind an answer that the send left as well is owed nothing and leaves the next poll's order as it stands, unless an earlier answer of the peer had taken a token with no request frame behind it: that debt stands, and the frame is owed the next token with requests staged first. A request frame that the send left behind a nonempty prefix of replies alone, in a batch that held no answer, has the next poll stage requests first as well.
    /// Restoring unaccepted frames newest first restores each request's state before its earliest unaccepted frame. This order leaves `reply_cursor` at the earliest unaccepted reply, `cursor` at the earliest unaccepted frame of the data round, and `ahead.0` at the earliest unaccepted frame of the short-request pass, where the next poll starts. An unaccepted frame of the data round ends the pass. An unaccepted frame of the pass that stood behind a longer read's frame of the batch, or in an owed pass, puts the count back to where it stood ahead of it and leaves the pass owed: the short reads behind a longer read's frame that left lead the next poll, and every later one until a batch takes a frame of a read.
    fn settle<C: Chunk, F>(&mut self, requests: &mut Requests<C, F>, taken: usize, now_us: u64) {
        let staged = std::mem::take(&mut self.staged);
        // `settle` checks the batch for answers before removing sent replies because it needs each reply's `terminal` state.
        let request = |frame: &Staged| !matches!(frame.source, Source::Reply(_));
        let answer = |frame: &Staged| {
            matches!(frame.source, Source::Reply(at) if self.replies[at as usize].is_some_and(|reply| {
                matches!(reply.terminal, Terminal::Parked | Terminal::Reading)
            }))
        };
        let replies_alone = taken > 0
            && staged[taken..].iter().any(request)
            && !staged[..taken].iter().any(request)
            && !staged.iter().any(answer);
        let mut ahead = None;
        for frame in &staged[..taken] {
            let behind = ahead;
            ahead = match frame.source {
                Source::Data { id, .. } => Some(id),
                _ => None,
            };
            match frame.source {
                Source::Empty(id) => {
                    if let Some(serve) = requests.serve_mut(id)
                        && serve.disarmed
                    {
                        self.open_wait(id, serve, now_us);
                    }
                }
                Source::Reply(at) => {
                    if let Some(reply) = self.replies[at as usize].take() {
                        self.put_results -= u32::from(reply.first);
                        // A reply names a record only as the terminal of an
                        // ended request, answering that request's own wire
                        // identity, so the binding to free is at that identity.
                        if let Some(id) = reply.table {
                            let wire = RequestId::from_wire(reply.request);
                            requests.unbind(reply.peer, wire.slot(), id);
                        }
                        if let Terminal::Error(status) = reply.terminal {
                            self.report.errors_by_status[status as usize - 1] += 1;
                        }
                    }
                }
                Source::Error(id, status) => {
                    unbind_sent(requests, id);
                    self.report.errors += 1;
                    self.report.errors_by_status[status as usize - 1] += 1;
                }
                Source::Data { hole: true, .. } => self.report.hole_resends += 1,
                // A fragment's first send opens a wait where every earlier fragment is acknowledged: the fragment's index was the request's `next` ahead of its staging, and that `next` is the base. A fragment sent beside an unacknowledged frame joins the wait that runs, as each does right behind another frame of its request in the batch, and one sent again opens none.
                Source::Data {
                    id,
                    index,
                    prior_next,
                    ..
                } => {
                    if behind != Some(id)
                        && let Some(serve) = requests.serve_mut(id)
                        && index == prior_next
                        && prior_next == serve.base
                    {
                        self.open_wait(id, serve, now_us);
                        if serve.rests() {
                            let end = self.due.len() as u32;
                            self.rested.insert(u32::from(id.slot()), end);
                            if self.waiters != 0 {
                                let gets = self.peer_gets[usize::from(serve.peer.0)];
                                self.offered |= gets.waiting > 0 || gets.live > self.get_places;
                            }
                        }
                    }
                }
            }
        }
        for frame in staged[taken..].iter().rev() {
            self.pacers[usize::from(frame.peer.0)].refund();
            self.shaper.refund(frame.bytes);
            let turn = &mut self.turns[usize::from(frame.peer.0)];
            match frame.source {
                // A reply of another kind took no part in the turn and leaves it as it stands, also where an answer stood aside behind it in the same poll.
                Source::Reply(at)
                    if !self.replies[at as usize].is_some_and(|reply| {
                        matches!(reply.terminal, Terminal::Parked | Terminal::Reading)
                    }) => {}
                // An answer ahead of this reply took a token, in the prefix the send took or in an earlier poll, so the debt behind it stands.
                Source::Reply(_) if frame.turn == ANSWERED && *turn == OWED => {}
                // This answer spent no token after all: the turn stands as it did ahead of it.
                Source::Reply(_) => *turn = frame.turn,
                // The last frame of the peer that left was an answer, or this frame left on the turn it was owed: it is owed the next token, unless an older reply that the send left as well puts the turn back below.
                _ if matches!(frame.turn, ANSWERED | OWED | YIELDED) => *turn = OWED,
                _ => {}
            }
            match frame.source {
                Source::Reply(_) => self.reply_cursor = frame.peer.0,
                Source::Empty(id) | Source::Error(id, _) | Source::Data { id, .. } => {
                    let slot = u32::from(id.slot());
                    if let Some(count) = frame.ahead {
                        self.ahead = (slot, self.ahead.1.max(count), count > 0);
                    } else {
                        self.cursor = slot;
                        self.open_burst = Some((slot, frame.burst));
                        // An unsent frame of the data round stages first in the next poll, ahead of the short-request pass.
                        (self.ahead.1, self.ahead.2) = (0, false);
                    }
                    // The round may have cleared the request's ready bit once it had staged every frame it had; the frame it gets back sets it again.
                    self.mark(id);
                }
            }
            match frame.source {
                Source::Reply(at) => self.requeue(frame.peer, at as usize),
                Source::Empty(id) => {
                    if let Some(serve) = requests.serve_mut(id) {
                        serve.empty_due = true;
                        if !serve.empty_sent() {
                            self.unsent = self.unsent.saturating_add(frame.bytes);
                            self.short_moved(0, frame.bytes);
                        }
                    }
                }
                Source::Error(id, status) => {
                    if let Some(serve) = requests.serve_mut(id) {
                        serve.error_due = Some(status);
                    }
                }
                Source::Data {
                    id,
                    index,
                    prior_next,
                    prior_resend,
                    hole,
                    ..
                } => {
                    if let Some(serve) = requests.serve_mut(id) {
                        if hole {
                            // ACKs run outside the poll that staged and settles this frame, so the base is the one the hole bit was cleared against.
                            serve.holes |= 1 << (index - serve.base);
                        } else {
                            serve.next = prior_next;
                            serve.resend = prior_resend;
                            if index == prior_next {
                                self.unsent = self.unsent.saturating_add(frame.bytes);
                                if serve.short() {
                                    self.short_moved(0, frame.bytes);
                                }
                            }
                        }
                    }
                }
            }
        }
        // A request frame that the walk leaves owed its peer's next token has the next poll stage requests first, which comes to it behind at most one visit of each ready request ahead of its slot and, on a shaped core, at most `SHORT_AHEAD` frames of short reads behind each frame of a longer one. A frame whose turn an answer that the send left as well put back is owed nothing and leaves the order as it stands.
        let owed = |frame: &Staged| {
            !matches!(frame.source, Source::Reply(_))
                && self.turns[usize::from(frame.peer.0)] == OWED
        };
        if staged[taken..].iter().any(owed) {
            self.replies_first = false;
        }
        // When `send` accepts a nonempty reply-only prefix of a batch that holds no answer and leaves a staged request frame unsent, the next poll stages requests first.
        if replies_alone {
            self.replies_first = false;
        }
        self.staged = staged;
    }

    /// Requeuing a peer's unsent replies newest first restores their original order at the ring head.
    fn requeue(&mut self, peer: PeerId, at: usize) {
        let width = self.config.replies;
        let reply = self.replies[at].take();
        let first = u32::from(reply.is_some_and(|reply| reply.first));
        let Some((head, len)) = self.reply_heads.get_mut(usize::from(peer.0)) else {
            self.put_results -= first;
            return;
        };
        if *len >= width {
            self.put_results -= first;
            return;
        }
        *head = if *head == 0 { width - 1 } else { *head - 1 };
        *len += 1;
        self.queued += 1;
        let to = usize::from(peer.0) * width as usize + *head as usize;
        self.replies[to] = reply;
        self.set_busy(peer.0);
    }

    #[inline]
    fn defer(&mut self, slot: u32) -> usize {
        self.unmark(slot);
        let slot = slot as usize;
        self.deferred[slot / 64] |= 1 << (slot % 64);
        slot / 64
    }

    /// Returns the deferred bits of `words` to the ready set; a bit already set counts zero, so `ready_count` stays the set's population.
    fn restore(&mut self, words: std::ops::RangeInclusive<usize>) {
        for word in words {
            let bits = std::mem::take(&mut self.deferred[word]);
            self.ready_count += (bits & !self.ready[word]).count_ones();
            self.ready[word] |= bits;
        }
    }

    /// Returns the body digest of fragment `index` when the row of the last chunk in `pieces` caches it.
    #[inline(always)]
    fn cached_digest<C>(
        &self,
        index: u32,
        pieces: &[Piece<'_, C>; MAX_PAYLOAD_SLICES],
    ) -> Option<[u8; DATA_DIGEST_LEN]> {
        if self.fragments == 0 {
            return None;
        }
        let ([Some((held, _)), None] | [Some(_), Some((held, _))]) = pieces else {
            return None;
        };
        let first = (held.range.start / u64::from(FRAGMENT_LEN)) as u32;
        let i = index.checked_sub(first)? as usize;
        if i >= self.fragments {
            return None;
        }
        let at = held.row as usize;
        (self.digest_valid[at] & (1 << i) != 0).then(|| self.digests[at * self.fragments + i])
    }

    /// Stages the next frame of the request in table slot `slot`, if it has one and its peer's pacing admits it, advancing the request as its send would. A frame that finds no pacing token behind a PARKED answer of its peer is owed the peer's next one.
    #[inline]
    fn stage_one<C: Chunk, F>(
        &mut self,
        requests: &mut Requests<C, F>,
        slot: u32,
        burst: u8,
        now_us: u64,
    ) -> Step {
        #[cfg(test)]
        SEND_VISITS.with(|total| total.set(total.get() + 1));
        let Some((id, serve)) = requests.live_serve(slot) else {
            return Step::Idle;
        };
        let pacer = &mut self.pacers[usize::from(serve.peer.0)];
        let Some(next) = candidate_frame(serve) else {
            return Step::Idle;
        };
        // A DATA fragment stages only while every byte of it is retained. The slice borrows the chunks alone, so the pieces stay usable while the body crc reads the zero runs.
        let held = &serve.chunks[..usize::from(serve.held).min(HELD_CHUNKS)];
        let count = serve.manifest.map_or(0, |manifest| manifest.count());
        let pieces = match next {
            Next::Data { index, .. } if index + 1 == count && !serve.read_complete => {
                return Step::Idle;
            }
            Next::Data { offset, len, .. } => {
                match cover(held, &(offset..offset + u64::from(len))) {
                    Some(pieces) => Some(pieces),
                    None => return Step::Idle,
                }
            }
            _ => None,
        };
        let bytes = wire_bytes(match next {
            Next::Data { len, .. } => u64::from(len),
            Next::Error(_) | Next::Empty => 0,
        });
        let turn = &mut self.turns[usize::from(serve.peer.0)];
        if !pacer.ready(now_us) {
            if *turn == ANSWERED {
                *turn = OWED;
            }
            return Step::Paced;
        }
        if !self.shaper.take(now_us, bytes) {
            self.egress_need = bytes;
            return Step::Throttled;
        }
        let last = matches!(next, Next::Data { index, hole: false, .. } if index + 1 == count);
        let (peer, epoch) = (serve.peer, serve.epoch);
        pacer.spend();
        let before = *turn;
        *turn = 0;
        // The hand-over builds the header and borrows the payload from the retained chunks.
        let source = match next {
            Next::Error(status) => {
                serve.error_due = None;
                Source::Error(id, status)
            }
            Next::Empty => {
                serve.empty_due = false;
                if !serve.empty_sent() {
                    self.unsent = self.unsent.saturating_sub(bytes);
                    self.short_moved(bytes, 0);
                }
                Source::Empty(id)
            }
            Next::Data {
                index,
                offset,
                len,
                hole,
            } => {
                let (body_crc, digest) = match pieces {
                    Some(pieces) => (
                        body_crc(
                            self.crc,
                            &mut serve.runs,
                            &self.window_crcs,
                            self.windows,
                            &pieces,
                            (&self.body_crcs, &self.body_crcs_held, self.fragments),
                            index,
                        ),
                        self.cached_digest(index, &pieces),
                    ),
                    None => (0, None),
                };
                let (prior_next, prior_resend) = (serve.next, serve.resend);
                let rounds = if !hole && index == serve.next {
                    0
                } else {
                    serve.repeats()
                };
                if hole {
                    serve.holes &= !(1 << (index - serve.base));
                } else if index == serve.next {
                    serve.next += 1;
                    serve.resend = serve.next;
                    self.unsent = self.unsent.saturating_sub(bytes);
                    if serve.short() {
                        self.short_moved(bytes, 0);
                    }
                } else {
                    serve.resend = index + 1;
                }
                Source::Data {
                    id,
                    index,
                    offset,
                    len,
                    prior_next,
                    prior_resend,
                    hole,
                    rounds,
                    body_crc,
                    digest,
                }
            }
        };
        self.stage(Staged {
            peer,
            epoch,
            source,
            bytes,
            burst,
            turn: before,
            ahead: None,
        });
        if last { Step::Last } else { Step::Sent }
    }

    /// Stages new fragments of the request in table slot `slot` that lie whole in the retained chunk of its next one, at most `room` of them, and returns their count. Each leaves the pacer, the shaper and the request as a call of [`stage_one`](Self::stage_one) for it would.
    /// A retained chunk stands behind its record's header and its own compare, so each of these fragments has its bytes whatever a later command of the read still owes. A request that owes an ERROR, a hole or a repeat has no run, and a run ends ahead of a fragment that lies in two chunks, that waits for the read's end, that the grant leaves out or that the pacer or the shaper refuses: `stage_one` decides that fragment.
    #[inline]
    fn stage_run<C: Chunk, F>(
        &mut self,
        requests: &mut Requests<C, F>,
        slot: u32,
        (burst, room): (u8, usize),
        now_us: u64,
    ) -> u8 {
        let Some((id, serve)) = requests.live_serve(slot) else {
            return 0;
        };
        let first = serve.next;
        let owes = serve.error_due.is_some() || serve.holes != 0 || serve.resend < first;
        let Some(manifest) = serve.manifest.filter(|_| !serve.ended && !owes) else {
            return 0;
        };
        // The last fragment waits for the end of the read.
        let open = u32::from(!serve.read_complete);
        let end = (manifest.count().saturating_sub(open)).min(serve.granted);
        if first >= end {
            return 0;
        }
        let total = manifest.total();
        let next = FragmentGeometry::fragment(first, total);
        let retained = serve.chunks[..usize::from(serve.held).min(HELD_CHUNKS)].iter();
        let Some(held) = retained.flatten().find(|held| held.holds(&next)) else {
            return 0;
        };
        let (peer, epoch) = (serve.peer, serve.epoch);
        let last = match held.range.end >= total {
            true => manifest.count(),
            false => (held.range.end / u64::from(FRAGMENT_LEN)) as u32,
        };
        let pacer = &mut self.pacers[usize::from(peer.0)];
        let room = (room as u64).min(pacer.credit(now_us)) as u32;
        let most = end.min(last).min(first.saturating_add(room)) - first;
        let part = |index: u32| {
            let range = FragmentGeometry::fragment(index, total);
            (range.start, (range.end - range.start) as u32)
        };
        let (mut count, mut unsent) = (0, 0);
        while count < most {
            let bytes = wire_bytes(u64::from(part(first + count).1));
            if !self.shaper.take(now_us, bytes) {
                break;
            }
            unsent += bytes;
            count += 1;
        }
        if count == 0 {
            return 0;
        }
        pacer.spend_all(count);
        let before = std::mem::take(&mut self.turns[usize::from(peer.0)]);
        self.unsent = self.unsent.saturating_sub(unsent);
        // The rows of the chunk's fragments, from the one that holds its first byte on.
        let row = held.row as usize * self.fragments;
        let handed = usize::from(self.body_crcs_held[held.row as usize]);
        let (crcs, digests) = (
            &self.body_crcs[row..][..handed],
            &self.digests[row..][..self.fragments],
        );
        let valid = self.digest_valid[held.row as usize];
        let windows = &self.window_crcs[held.row as usize * self.windows..][..self.windows];
        let lead = (held.range.start / u64::from(FRAGMENT_LEN)) as u32;
        let (crc, runs, resend) = (self.crc, &mut serve.runs, serve.resend);
        self.staged.extend((0..count).map(|at| {
            let index = first + at;
            let (offset, len) = part(index);
            let place = (index - lead) as usize;
            let body_crc = match crcs.get(place) {
                Some(body_crc) => *body_crc,
                None => {
                    let within = held.within(&(offset..offset + u64::from(len)));
                    held.chunk.crc(crc, runs, windows, within)
                }
            };
            let digest = (digests.get(place)).filter(|_| valid >> place & 1 != 0);
            Staged {
                peer,
                epoch,
                source: Source::Data {
                    id,
                    index,
                    offset,
                    len,
                    prior_next: index,
                    prior_resend: if at == 0 { resend } else { index },
                    hole: false,
                    rounds: 0,
                    body_crc,
                    digest: digest.copied(),
                },
                bytes: wire_bytes(u64::from(len)),
                burst: burst + at as u8,
                turn: if at == 0 { before } else { 0 },
                ahead: None,
            }
        }));
        serve.next = first + count;
        serve.resend = serve.next;
        count as u8
    }
}

impl<C, F> Requests<C, F> {
    #[inline]
    pub(super) fn get_is_ended(&self, id: RequestId) -> bool {
        self.serve(id).is_none_or(|serve| serve.ended)
    }

    #[cfg(test)]
    pub(super) fn get_retained(&self, id: RequestId) -> usize {
        self.serve(id).map_or(0, |serve| usize::from(serve.held))
    }

    /// The chunks request `id` retains, in payload order.
    #[cfg(test)]
    pub(super) fn get_chunks(&self, id: RequestId) -> impl Iterator<Item = &C> {
        self.serve(id)
            .into_iter()
            .flat_map(|serve| serve.chunks.iter().flatten().map(|held| &held.chunk))
    }

    #[inline]
    pub(super) fn get_granted(&mut self, id: RequestId) {
        if let Some(serve) = self.serve_mut(id) {
            serve.commanded += 1;
        }
    }
}

/// A datagram's bytes on the wire: the link, network and transport headers, the frame header and `payload` bytes.
#[inline(always)]
fn wire_bytes(payload: u64) -> u64 {
    (FRAME_OVERHEAD + HEADER_LEN) as u64 + payload
}

/// The wire bytes of the DATA frames that carry a payload of `total` bytes from fragment `next` on. A payload of no bytes takes one frame.
#[inline(always)]
fn unsent_bytes(total: u64, next: u32) -> u64 {
    let frames = FragmentGeometry::fragments(total).max(1);
    let sent = (u64::from(next) * u64::from(FRAGMENT_LEN)).min(total);
    let frames = frames.saturating_sub(u64::from(next));
    (total - sent).saturating_add(frames.saturating_mul(wire_bytes(0)))
}

#[cfg(test)]
thread_local! {
    /// Data-round request visits on this thread, so a test can bound a poll's work.
    static SEND_VISITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Cells of waiting GETs read for the next one to leave the wait, on this thread.
    static WAIT_VISITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(super) fn take_send_visits() -> usize {
    SEND_VISITS.with(|total| total.replace(0))
}

#[cfg(test)]
pub(super) fn take_wait_visits() -> usize {
    WAIT_VISITS.with(|total| total.replace(0))
}

/// A copy that keeps the staged batch's capacity, the poll's batch bound,
/// so an empty batch keeps the copy's poll budget; a copy whose allocator
/// returned more capacity panics.
#[cfg(test)]
impl Clone for ServeCore {
    fn clone(&self) -> Self {
        let Self {
            config,
            ended_since_scan,
            release_due,
            pacers,
            shaper,
            egress_need,
            replies_first,
            replies,
            reply_heads,
            queued,
            put_results,
            reply_busy,
            turns,
            reply_cursor,
            cursor,
            open_burst,
            tick_due_us,
            ready,
            ready_count,
            deferred,
            due,
            ended,
            holding,
            holders,
            staged,
            report,
            commands,
            gets,
            read_backed,
            peer_gets,
            get_places,
            common_gets,
            common_held,
            waiting,
            waits,
            waiters,
            rested,
            offered,
            woken,
            unsent,
            crc,
            rows,
            window_crcs,
            windows,
            digests,
            digest_valid,
            fragments,
            body_crcs,
            body_crcs_held,
            long,
            ahead,
            unsent_short,
        } = self;
        let mut copy = Vec::with_capacity(staged.capacity());
        copy.extend_from_slice(staged);
        assert_eq!(copy.capacity(), staged.capacity(), "the copy's batch");
        Self {
            config: *config,
            ended_since_scan: *ended_since_scan,
            release_due: *release_due,
            pacers: pacers.clone(),
            shaper: *shaper,
            egress_need: *egress_need,
            replies_first: *replies_first,
            replies: replies.clone(),
            reply_heads: reply_heads.clone(),
            queued: *queued,
            put_results: *put_results,
            reply_busy: reply_busy.clone(),
            turns: turns.clone(),
            reply_cursor: *reply_cursor,
            cursor: *cursor,
            open_burst: *open_burst,
            tick_due_us: *tick_due_us,
            ready: ready.clone(),
            ready_count: *ready_count,
            deferred: deferred.clone(),
            due: due.clone(),
            ended: ended.clone(),
            holding: holding.clone(),
            holders: *holders,
            long: long.clone(),
            ahead: *ahead,
            staged: copy,
            report: *report,
            commands: *commands,
            gets: *gets,
            read_backed: *read_backed,
            peer_gets: peer_gets.clone(),
            get_places: *get_places,
            common_gets: *common_gets,
            common_held: *common_held,
            waiting: waiting.clone(),
            waits: waits.clone(),
            waiters: *waiters,
            rested: rested.clone(),
            offered: *offered,
            woken: woken.clone(),
            unsent: *unsent,
            unsent_short: *unsent_short,
            crc: *crc,
            rows: *rows,
            window_crcs: window_crcs.clone(),
            windows: *windows,
            digests: digests.clone(),
            digest_valid: digest_valid.clone(),
            fragments: *fragments,
            body_crcs: body_crcs.clone(),
            body_crcs_held: body_crcs_held.clone(),
        }
    }
}

/// Every field, the staged batch's capacity included.
#[cfg(test)]
impl std::fmt::Debug for ServeCore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self {
            config,
            ended_since_scan,
            release_due,
            pacers,
            shaper,
            egress_need,
            replies_first,
            replies,
            reply_heads,
            queued,
            put_results,
            reply_busy,
            turns,
            reply_cursor,
            cursor,
            open_burst,
            tick_due_us,
            ready,
            ready_count,
            deferred,
            due,
            ended,
            holding,
            holders,
            staged,
            report,
            commands,
            gets,
            read_backed,
            peer_gets,
            get_places,
            common_gets,
            common_held,
            waiting,
            waits,
            waiters,
            rested,
            offered,
            woken,
            unsent,
            crc,
            rows,
            window_crcs,
            windows,
            digests,
            digest_valid,
            fragments,
            body_crcs,
            body_crcs_held,
            long,
            ahead,
            unsent_short,
        } = self;
        f.debug_struct("ServeCore")
            .field("config", config)
            .field("ended_since_scan", ended_since_scan)
            .field("release_due", release_due)
            .field("pacers", pacers)
            .field("shaper", shaper)
            .field("egress_need", egress_need)
            .field("replies_first", replies_first)
            .field("replies", replies)
            .field("reply_heads", reply_heads)
            .field("queued", queued)
            .field("put_results", put_results)
            .field("reply_busy", reply_busy)
            .field("turns", turns)
            .field("reply_cursor", reply_cursor)
            .field("cursor", cursor)
            .field("open_burst", open_burst)
            .field("tick_due_us", tick_due_us)
            .field("ready", ready)
            .field("ready_count", ready_count)
            .field("deferred", deferred)
            .field("due", due)
            .field("ended", ended)
            .field("holding", holding)
            .field("holders", holders)
            .field("long", long)
            .field("ahead", ahead)
            .field("staged", staged)
            .field("batch", &staged.capacity())
            .field("report", report)
            .field("commands", commands)
            .field("gets", gets)
            .field("read_backed", read_backed)
            .field("peer_gets", peer_gets)
            .field("get_places", get_places)
            .field("common_gets", common_gets)
            .field("common_held", common_held)
            .field("waiting", waiting)
            .field("waits", waits)
            .field("waiters", waiters)
            .field("rested", rested)
            .field("offered", offered)
            .field("woken", woken)
            .field("unsent", unsent)
            .field("unsent_short", unsent_short)
            .field("crc", crc)
            .field("rows", rows)
            .field("window_crcs", window_crcs)
            .field("windows", windows)
            .field(
                "digests",
                &CachedDigests {
                    digests,
                    digest_valid,
                    fragments: *fragments,
                },
            )
            .field("digest_valid", digest_valid)
            .field("fragments", fragments)
            .field("body_crcs", body_crcs)
            .field("body_crcs_held", body_crcs_held)
            .finish()
    }
}

#[cfg(test)]
struct CachedDigests<'a> {
    digests: &'a [[u8; DATA_DIGEST_LEN]],
    digest_valid: &'a [u64],
    fragments: usize,
}

#[cfg(test)]
impl std::fmt::Debug for CachedDigests<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut list = f.debug_list();
        for (row, valid) in self.digest_valid.iter().enumerate() {
            for i in (0..self.fragments).filter(|i| valid & (1 << i) != 0) {
                list.entry(&(row, i, &self.digests[row * self.fragments + i]));
            }
        }
        list.finish()
    }
}

#[cfg(test)]
impl ServeCore {
    /// The byte cost of the frame the shaper refused last, zero when none
    /// waits.
    pub(super) fn egress_need(&self) -> u64 {
        self.egress_need
    }

    /// Makes the next poll stage replies before requests, so a test can plant the order in which replies that fill the batch leave a ready request unstaged.
    pub(super) fn stage_replies_first(&mut self) {
        self.replies_first = true;
    }

    /// Whether `peer`'s pacer holds `datagrams` tokens at `now_us`.
    pub(super) fn paced(&self, peer: PeerId, now_us: u64, datagrams: u32) -> bool {
        let mut pacer = self.pacers[usize::from(peer.0)];
        (0..datagrams).all(|_| pacer.take(now_us))
    }

    /// Checks the indexes that let ticks, releases and data rounds skip requests: every live request with a frame to send has its ready bit set; every unended request's due time is at most its deadline, the retry of any wait on receipt, and, unless disarmed, its retry from its progress time; a waiting request is armed; an ended request's due time is `u64::MAX`; a slot's ended bit is set exactly when its request ended; a free slot carries no bit and a `u64::MAX` due time; the tick bound is at most every due time; the ready and queued-reply counts match their sets; the GET count matches the table's live GET records; the unsent sum equals the unended requests' shares; every deferred bit returned to the ready set; every request's chunks fill from the first slot; every request keeping a passed or ended chunk a device reads has its holding bit set; and an ended request keeps a chunk exactly while its holding bit is set.
    pub(super) fn check_indexes<C: Chunk, F>(&self, requests: &Requests<C, F>) {
        let retry_us = self.config.retry_us;
        let bit = |words: &[u64], slot: usize| words[slot / 64] & (1 << (slot % 64)) != 0;
        let mut gets = 0u32;
        let mut unsent = 0u64;
        let mut unsent_short = (0u64, 0u32);
        for slot in 0..requests.table().slots() as usize {
            let (ready, ended, due) = (
                bit(&self.ready, slot),
                bit(&self.ended, slot),
                self.due[slot],
            );
            assert!(self.tick_due_us <= due, "the tick bound covers slot {slot}");
            let Some(serve) = requests
                .table()
                .live_id(slot as u32)
                .and_then(|id| requests.serve(id))
            else {
                assert!(
                    !ready && !ended && due == u64::MAX && !bit(&self.long, slot),
                    "free slot {slot} carries an index"
                );
                continue;
            };
            gets += 1;
            if !serve.ended {
                unsent += serve.unsent();
                unsent_short.0 += serve.unsent_short();
                unsent_short.1 += u32::from(serve.unsent_short() > 0);
            }
            assert_eq!(
                bit(&self.long, slot),
                serve.manifest.is_some_and(|manifest| manifest.count() > 1),
                "slot {slot}'s long bit"
            );
            let ends = serve.ended || serve.commanded > 0 || serve.manifest.is_some();
            assert!(
                serve.ending || !ends,
                "slot {slot}'s GET counts as ending from its read's start"
            );
            assert!(
                ready || next_frame(serve).is_none(),
                "slot {slot} has a frame but no ready bit"
            );
            assert_eq!(ended, serve.ended, "slot {slot}'s ended bit");
            assert!(
                serve.holes == 0
                    || serve.base + (u64::BITS - serve.holes.leading_zeros()) <= serve.next,
                "slot {slot} queues a hole at or past its next fragment"
            );
            assert!(
                serve
                    .chunks
                    .windows(2)
                    .all(|pair| pair[1].is_none() || pair[0].is_some()),
                "slot {slot} holds a later chunk with an earlier slot free"
            );
            assert_eq!(
                usize::from(serve.held),
                serve.chunks.iter().flatten().count(),
                "slot {slot}'s held count matches its chunks"
            );
            let horizon = serve.horizon();
            let holds = serve
                .chunks
                .iter()
                .flatten()
                .any(|held| held.range.end <= horizon && held.chunk.device_held());
            assert!(
                !holds || bit(&self.holding, slot),
                "slot {slot} holds a device-read chunk without its holding bit"
            );
            if serve.ended {
                assert_eq!(
                    serve.chunks.iter().any(Option::is_some),
                    bit(&self.holding, slot),
                    "ended slot {slot} keeps a chunk exactly while its holding bit is set"
                );
                assert_eq!(due, u64::MAX, "ended slot {slot} has no due time");
                continue;
            }
            let mut bound = serve.deadline_us;
            if let Some(at) = serve.retry_at(retry_us) {
                assert!(!serve.disarmed, "slot {slot} waits while disarmed");
                bound = bound.min(at);
            } else if !serve.disarmed {
                bound = bound.min(serve.retry_from_progress(retry_us));
            }
            assert!(due <= bound, "slot {slot}'s due time bounds its timers");
        }
        let ready: u32 = self.ready.iter().map(|word| word.count_ones()).sum();
        assert_eq!(self.ready_count, ready, "the ready count matches the set");
        let holders: u32 = self.holding.iter().map(|word| word.count_ones()).sum();
        assert_eq!(self.holders, holders, "the holder count matches the set");
        assert!(
            self.deferred.iter().all(|&word| word == 0),
            "a poll returns its deferred bits"
        );
        assert!(
            self.ahead.1 <= SHORT_AHEAD,
            "the short-request pass's count stays within its bound"
        );
        let queued: u32 = self.reply_heads.iter().map(|&(_, len)| len).sum();
        assert_eq!(self.queued, queued, "the queued count matches the rings");
        let results = self.replies.iter().flatten().filter(|reply| reply.first);
        assert_eq!(
            self.put_results as usize,
            results.count(),
            "the first PUT RESULT count matches the rings"
        );
        let width = self.config.replies as usize;
        for (peer, &(head, len)) in self.reply_heads.iter().enumerate() {
            let busy = self.reply_busy[peer / 64] & (1 << (peer % 64)) != 0;
            assert_eq!(busy, len > 0, "peer {peer}'s busy bit matches its ring");
            let ring = &self.replies[peer * width..(peer + 1) * width];
            let outside = (len as usize..width).map(|at| (head as usize + at) % width);
            assert!(
                outside.into_iter().all(|at| ring[at].is_none()),
                "peer {peer}'s ring holds an entry outside its queued count"
            );
        }
        let mut rested: Vec<u32> = self.rested.forward(self.due.len() as u32).collect();
        rested.sort_unstable();
        let resting = |slot: &u32| {
            let id = requests.table().live_id(*slot);
            id.and_then(|id| requests.serve(id))
                .is_some_and(Serve::rests)
        };
        let slots = 0..requests.table().slots();
        assert_eq!(
            rested,
            slots.filter(resting).collect::<Vec<_>>(),
            "the finished GETs of one fragment match the list by age"
        );
        assert_eq!(
            self.gets, gets,
            "the GET count matches the table's live GET records"
        );
        let peer_gets: Vec<PeerGets> = (0..requests.table().peers())
            .map(|peer| self.walked(requests, PeerId(peer)))
            .collect();
        assert_eq!(
            &*self.peer_gets, &*peer_gets,
            "each peer's counts match its GET records and its waiting cells"
        );
        let past = |gets: &PeerGets| gets.live.saturating_sub(self.get_places);
        assert_eq!(
            self.common_held,
            peer_gets.iter().map(past).sum::<u32>(),
            "the common count matches each peer's live GET records past its own places"
        );
        assert!(
            self.common_held <= self.common_gets,
            "live GET records past their peers' own places stay within the common ones"
        );
        assert_eq!(
            self.waiters as usize,
            self.waiting.iter().flatten().count(),
            "the count of waiting GETs matches the occupied cells"
        );
        assert!(
            (0..self.peer_gets.len() as u16).map(PeerId).all(|peer| {
                let cells = self.waiting.iter().enumerate();
                let of_peer = cells.filter_map(|(at, cell)| {
                    let ask = cell.filter(|ask| ask.session.peer == peer)?;
                    Some((ask.deadline_us, at as u32))
                });
                let mut asks: Vec<_> = of_peer.collect();
                asks.sort_unstable();
                let listed = self.waits.forward(self.waits_end(peer));
                asks.into_iter().map(|(_, at)| at).eq(listed)
            }),
            "each peer's list holds its waiting cells by deadline and cell"
        );
        let offers = |slot| {
            let id = requests.table().live_id(slot);
            let serve = id.and_then(|id| requests.serve(id));
            let gets = serve.map(|serve| self.peer_gets[usize::from(serve.peer.0)]);
            gets.is_some_and(|gets| gets.waiting > 0 || gets.live > self.get_places)
        };
        assert!(
            self.waiters == 0
                || self.offered
                || !self.rested.forward(self.due.len() as u32).any(offers),
            "a finished GET whose place a waiting GET can take is looked for"
        );
        assert_eq!(
            self.unsent, unsent,
            "the unsent sum matches the unended requests' frames"
        );
        assert_eq!(
            self.unsent_short, unsent_short,
            "the short sum matches the frames of the unended requests the short-request pass takes"
        );
    }
}

/// `Answer` records the outcome of a single frame's PARKED reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Answer {
    /// The peer's ring took a new answer.
    Queued,
    /// The ring still queued the request's answer, which answers this frame too.
    Shared,
    /// The ring was full and dropped the answer, with the count.
    Dropped,
}

/// A bound on the reply rings' geometry that [`ServeCore::charge`] holds a start to. Past it one `u32` of the rings' arithmetic would wrap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReplyBound {
    /// One ring holds at most `2^31` entries: queueing adds a ring's head and its length, each below the width, before it wraps the sum to the width.
    Ring,
    /// The rings hold at most `u32::MAX` entries over every peer: the core counts the queued ones in a `u32`, and a staged reply carries its entry's index over all rings in a `u32`.
    Count,
}

enum Step {
    Sent,
    /// The visit staged the request's final DATA fragment with `hole: false`, so the scheduler can unmark the slot.
    Last,
    /// The slot holds no live request or its request has no frame to send, or the peer has no reply queued.
    Idle,
    /// The peer is out of pacing tokens.
    Paced,
    /// The core's shaper holds fewer than the frame's bytes, plus the bytes reserved for a waiting request when a reply asks; its round stops for the poll, and the next poll's round starts at this source.
    Throttled,
    /// A reply round's ring passed an emptied entry.
    Passed,
    /// A reply round's PARKED answer stood aside for a request frame that its peer's turn owes a token.
    Aside,
}

/// A poll's staged batch on its way to the caller's `send`: [`next`](Iterator::next) builds the whole frame of any source, and [`follow`](Frames::follow) what a run's next frame has of its own.
pub struct Handed<'c, 'a, C, F> {
    requests: &'c Requests<C, F>,
    replies: &'c [Option<Reply>],
    staged: &'c [Staged],
    /// The entry of `staged` that leaves next.
    at: usize,
    /// The retained chunk that held the whole of the fragment `follow` last handed over, of the request whose run goes on.
    chunk: Option<&'c Held<C>>,
    arena: PhantomData<&'a ()>,
}

impl<'c, 'a, C: Retained<'a>, F> Iterator for Handed<'c, 'a, C, F> {
    type Item = Out<'c, 'a>;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        let staged = self.staged.get(self.at)?;
        self.at += 1;
        self.chunk = None;
        Some(frame(self.requests, self.replies, staged))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let left = self.staged.len() - self.at;
        (left, Some(left))
    }
}

impl<'c, 'a, C: Retained<'a>, F> Frames<'c, 'a> for Handed<'c, 'a, C, F> {
    #[inline(always)]
    fn follow<'b>(
        &mut self,
        payload: &mut [Payload<'b, 'a>; MAX_PAYLOAD_SLICES],
    ) -> Option<Fragment>
    where
        'c: 'b,
    {
        let [ahead, staged] = self.staged.get(self.at.checked_sub(1)?..=self.at)? else {
            return None;
        };
        // Zero rounds mark a fragment's first send, in both entries.
        let Source::Data {
            id: leader,
            index: last,
            rounds: 0,
            ..
        } = &ahead.source
        else {
            return None;
        };
        let Source::Data {
            id,
            index,
            offset,
            len,
            rounds: 0,
            body_crc,
            digest,
            ..
        } = &staged.source
        else {
            return None;
        };
        if leader != id || last + 1 != *index {
            return None;
        }
        let range = *offset..*offset + u64::from(*len);
        if self.chunk.is_none_or(|held| !held.holds(&range)) {
            let chunks = self.requests.serve(*id)?.held_chunks();
            self.chunk = chunks.iter().flatten().find(|held| held.holds(&range));
        }
        match self.chunk {
            Some(held) => payload[0] = held.payload(held.within(&range)),
            None => *payload = pieces(self.requests.serve(*id)?.held_chunks(), &range)?,
        }
        self.at += 1;
        Some(Fragment {
            index: *index,
            offset: *offset,
            len: *len,
            body_crc: *body_crc,
            digest: *digest,
        })
    }
}

/// `frame` builds the header from `staged.source` and borrows DATA payloads from the request's retained chunks. Missing chunks produce an empty payload, which encoding rejects; a source whose request left the table yields a header of its kind with a zero request and key.
/// Always inlined, so the hand-over iterator's `next` builds each `Out` without a further call and copy.
#[inline(always)]
fn frame<'c, 'a, C: Retained<'a>, F>(
    requests: &'c Requests<C, F>,
    replies: &[Option<Reply>],
    staged: &Staged,
) -> Out<'c, 'a> {
    let empty = [Payload::EMPTY; MAX_PAYLOAD_SLICES];
    let bound = |id: RequestId| {
        requests
            .serve(id)
            .and_then(|serve| serve.manifest.map(|manifest| (serve, manifest)))
    };
    let (header, payload, body_crc, digest) = match staged.source {
        Source::Reply(at) => {
            let Some(reply) = replies.get(at as usize).copied().flatten() else {
                debug_assert!(
                    false,
                    "a staged reply's ring entry holds it until it settles"
                );
                return Out {
                    peer: staged.peer,
                    epoch: staged.epoch,
                    header: header(Kind::Error, 0, [0; 32]),
                    payload: empty,
                    body_crc: 0,
                    digest: None,
                    resend: 0,
                };
            };
            let header = match reply.terminal {
                Terminal::Complete(_) => {
                    debug_assert!(false, "a completed GET's row queues no reply");
                    header(Kind::Error, 0, [0; 32])
                }
                Terminal::Error(status) => Header {
                    status: status as u16,
                    ..header(Kind::Error, reply.request, reply.key)
                },
                Terminal::Put(put) => Header {
                    flags: put.flags,
                    count: put.count,
                    grant: put.grant,
                    status: put.status,
                    index: put.index,
                    offset: put.offset,
                    ..manifest_header(put.kind, reply.request, reply.key, &put.manifest)
                },
                Terminal::Invalidated(low, high) => Header {
                    allocation: low,
                    offset: high,
                    ..header(Kind::Invalidated, reply.request, reply.key)
                },
                Terminal::Parked | Terminal::Reading => {
                    header(Kind::Parked, reply.request, reply.key)
                }
            };
            (header, empty, 0, None)
        }
        Source::Error(id, status) => {
            let (request, key) = requests
                .serve(id)
                .map_or((0, [0; 32]), |serve| (serve.request, serve.fingerprint.key));
            let header = Header {
                status: status as u16,
                ..header(Kind::Error, request, key)
            };
            (header, empty, 0, None)
        }
        Source::Empty(id) => {
            let header = bound(id).map_or_else(
                || header(Kind::Data, 0, [0; 32]),
                |(serve, manifest)| {
                    manifest_header(Kind::Data, serve.request, serve.fingerprint.key, &manifest)
                },
            );
            (header, empty, 0, None)
        }
        Source::Data {
            id,
            index,
            offset,
            len,
            body_crc,
            digest,
            ..
        } => match bound(id) {
            Some((serve, manifest)) => {
                let header = Header {
                    index,
                    offset,
                    datagram_len: len,
                    ..manifest_header(Kind::Data, serve.request, serve.fingerprint.key, &manifest)
                };
                // Staging took `offset` and `len` from the fragment's geometry under this manifest.
                let range = offset..offset + u64::from(len);
                match pieces(serve.held_chunks(), &range) {
                    Some(payload) => (header, payload, body_crc, digest),
                    None => (header, empty, 0, None),
                }
            }
            None => (header(Kind::Data, 0, [0; 32]), empty, 0, None),
        },
    };
    let resend = match staged.source {
        Source::Data { rounds, .. } => rounds,
        // The wait opens as the first send settles, so the frame of an open wait went out before.
        Source::Empty(id) => match requests.serve(id) {
            Some(serve) if serve.empty_sent() => serve.repeats(),
            _ => 0,
        },
        Source::Reply(_) | Source::Error(..) => 0,
    };
    Out {
        peer: staged.peer,
        epoch: staged.epoch,
        header,
        payload,
        body_crc,
        digest,
        resend,
    }
}

/// Derives the CRC32C of the fragment `pieces` locate across a request's retained chunks using checksum rows in `rows` and the request's zero runs.
#[inline(always)]
fn body_crc<C: Chunk>(
    crc: Crc32c,
    runs: &mut ZeroRuns,
    rows: &[u32],
    windows: usize,
    pieces: &[Piece<'_, C>; MAX_PAYLOAD_SLICES],
    handed: (&[u32], &[u8], usize),
    index: u32,
) -> u32 {
    let mut pieces = pieces.iter().flatten();
    let Some((held, within)) = pieces.next() else {
        return 0;
    };
    let row = |held: &Held<C>| &rows[held.row as usize * windows..][..windows];
    let part = |runs: &mut ZeroRuns, held: &Held<C>, within: &Range<usize>| {
        let first = (held.range.start / u64::from(FRAGMENT_LEN)) as u32;
        let at = index.checked_sub(first).map(|at| at as usize);
        match at.filter(|at| *at < usize::from(handed.1[held.row as usize])) {
            Some(at) => handed.0[held.row as usize * handed.2 + at],
            None => held.chunk.crc(crc, runs, row(held), within.clone()),
        }
    };
    let mut body = part(runs, held, within);
    for (held, within) in pieces {
        let len = (within.end - within.start) as u64;
        let next = part(runs, held, within);
        body = crc.combine(body, &runs.run(crc, len), next);
    }
    body
}

/// Whether an ACK names `manifest` and `key`.
fn matches_manifest(header: &Header, manifest: &Manifest, key: &[u8; 32]) -> bool {
    header.allocation == manifest.allocation
        && header.metadata_len == manifest.metadata_len
        && header.body_len == manifest.body_len
        && header.total == manifest.total()
        && header.count == manifest.count()
        && crate::index::same_key(&header.key, key)
}

pub(crate) fn header(kind: Kind, request: u64, key: [u8; 32]) -> Header {
    Header {
        flags: 0,
        put_ahead: 0,
        cut_ahead: 0,
        kind,
        principal: 0,
        key_epoch: 0,
        owner_nonce: [0; 16],
        client_nonce: [0; 16],
        request,
        sequence: 0,
        allocation: 0,
        total: 0,
        metadata_len: 0,
        body_len: 0,
        index: 0,
        count: 0,
        offset: 0,
        datagram_len: 0,
        grant: 0,
        status: 0,
        remaining_ms: 0,
        key,
        epoch: 0,
        tag: [0; 16],
    }
}

pub(super) fn manifest_header(
    kind: Kind,
    request: u64,
    key: [u8; 32],
    manifest: &Manifest,
) -> Header {
    Header {
        allocation: manifest.allocation,
        total: manifest.total(),
        metadata_len: manifest.metadata_len,
        body_len: manifest.body_len,
        count: manifest.count(),
        ..header(kind, request, key)
    }
}

/// The frame a request sends next; a DATA fragment's payload is taken from the retained chunks when the batch is handed over.
#[derive(Clone, Copy)]
enum Next {
    Error(Status),
    Empty,
    Data {
        index: u32,
        offset: u64,
        len: u32,
        /// The fragment comes from a hole round.
        hole: bool,
    },
}

fn unbind_sent<C, F>(requests: &mut Requests<C, F>, id: RequestId) {
    if let Some(serve) = requests.serve(id) {
        debug_assert!(serve.ended, "a request frees its binding once it ended");
        if serve.ended {
            let (peer, wire) = (serve.peer, RequestId::from_wire(serve.request));
            requests.unbind(peer, wire.slot(), id);
        }
    }
}

#[inline(always)]
fn candidate_frame<C: AsRef<[u8]>>(serve: &Serve<C>) -> Option<Next> {
    if let Some(status) = serve.error_due {
        return Some(Next::Error(status));
    }
    if serve.ended {
        return None;
    }
    let manifest = serve.manifest?;
    if serve.empty_due {
        return Some(Next::Empty);
    }
    let hole = serve.holes != 0;
    let index = if hole {
        serve.base + serve.holes.trailing_zeros()
    } else if serve.resend < serve.next {
        serve.resend.max(serve.base)
    } else {
        serve.next
    };
    if index >= manifest.count() || (index == serve.next && index >= serve.granted) {
        return None;
    }
    let range = FragmentGeometry::fragment(index, manifest.total());
    Some(Next::Data {
        index,
        offset: range.start,
        len: (range.end - range.start) as u32,
        hole,
    })
}

/// The next frame `serve` sends: its candidate frame, a DATA fragment only while its bytes are retained.
#[cfg(test)]
fn next_frame<C: AsRef<[u8]>>(serve: &Serve<C>) -> Option<Next> {
    let next = candidate_frame(serve)?;
    if let Next::Data {
        index, offset, len, ..
    } = next
    {
        let count = serve.manifest.map_or(0, |manifest| manifest.count());
        if index + 1 == count && !serve.read_complete {
            return None;
        }
        cover(serve.held_chunks(), &(offset..offset + u64::from(len)))?;
    }
    Some(next)
}

/// The queued holes after the base advanced by `by` fragments: bit `i` moves to `i - by`, and the bits the base passed drop.
#[inline(always)]
fn shift_holes(holes: u64, by: u32) -> u64 {
    if by >= u64::BITS { 0 } else { holes >> by }
}

/// The holes a receipt `mask` leaves among the `span` fragments from the base up to the highest held one, bit `i` for the fragment `i` above the base: the base itself and every fragment below the highest whose mask bit is clear.
#[inline(always)]
fn holes_below(mask: u64, span: u32) -> u64 {
    let span = span.min(u64::BITS);
    let within = if span == u64::BITS {
        u64::MAX
    } else {
        (1u64 << span) - 1
    };
    !(mask << 1) & within
}

/// The pieces of retained `chunks` that hold payload bytes `range`, in order, each a transmit source when its chunk can be one, or `None` while any byte is not retained.
#[inline(always)]
fn pieces<'c, 'a, C: Retained<'a>>(
    chunks: &'c [Option<Held<C>>],
    range: &Range<u64>,
) -> Option<[Payload<'c, 'a>; MAX_PAYLOAD_SLICES]> {
    let mut out = [Payload::EMPTY; MAX_PAYLOAD_SLICES];
    for (piece, (held, within)) in out
        .iter_mut()
        .zip(cover(chunks, range)?.into_iter().flatten())
    {
        *piece = held.payload(within);
    }
    Some(out)
}

/// One piece of a fragment: the retained chunk holding it and the range of the chunk's bytes it covers.
type Piece<'c, C> = Option<(&'c Held<C>, Range<usize>)>;

/// The retained chunks that hold payload bytes `range`, in order, or `None` while any byte is not retained.
/// `chunks` is the request's held prefix: the slots compact, so every slot in it holds a chunk.
#[inline(always)]
fn cover<'c, C>(
    chunks: &'c [Option<Held<C>>],
    range: &Range<u64>,
) -> Option<[Piece<'c, C>; MAX_PAYLOAD_SLICES]> {
    let mut out = [None, None];
    let mut at = range.start;
    let mut used = 0;
    for held in chunks.iter().flatten() {
        if at >= range.end || held.range.end <= at || held.range.start > at {
            continue;
        }
        let end = range.end.min(held.range.end);
        *out.get_mut(used)? = Some((
            held,
            (at - held.range.start) as usize..(end - held.range.start) as usize,
        ));
        used += 1;
        at = end;
    }
    (at == range.end).then_some(out)
}

/// The first slot at or above `from` whose due time in `due` is at or before `now_us`.
pub(super) fn next_due(due: &[u64], from: usize, now_us: u64) -> Option<usize> {
    let rest = due.get(from..)?;
    let (groups, tail) = rest.as_chunks::<8>();
    for (n, group) in groups.iter().enumerate() {
        // Eight slots are tested together so the compares can vectorize.
        if group.iter().fold(false, |any, &at| any | (at <= now_us)) {
            let at = group.iter().position(|&at| at <= now_us)?;
            return Some(from + n * 8 + at);
        }
    }
    let at = tail.iter().position(|&at| at <= now_us)?;
    Some(from + groups.len() * 8 + at)
}

/// The first set bit at or after bit `from` in `words`, wrapping once to the bits before it; `from` is below the bit count, and bits at or past the count stay clear.
#[inline]
pub(super) fn next_set_wrapping(words: &[u64], from: u32) -> Option<u32> {
    if let [word] = words {
        // Rotating `from` to bit 0 orders the bits from `from` on before those below it.
        let bits = word.rotate_right(from);
        return (bits != 0).then(|| (from + bits.trailing_zeros()) % 64);
    }
    next_set(words, from).or_else(|| next_set(words, 0))
}

/// The first bit at or above bit `from` that is set in `words` and clear in `mask`; `mask` holds at least as many words as `words`.
fn next_clear_of(words: &[u64], mask: &[u64], from: u32) -> Option<u32> {
    let start = from as usize / 64;
    let first = words.get(start)? & !mask[start] & (u64::MAX << (from % 64));
    if first != 0 {
        return Some((start * 64) as u32 + first.trailing_zeros());
    }
    let (n, word) = words[start + 1..]
        .iter()
        .zip(&mask[start + 1..])
        .map(|(word, mask)| word & !mask)
        .enumerate()
        .find(|(_, word)| *word != 0)?;
    Some(((start + 1 + n) * 64) as u32 + word.trailing_zeros())
}

#[cfg(test)]
#[path = "serve_chunk_tests.rs"]
mod chunk_tests;

#[cfg(test)]
#[path = "serve_rows_tests.rs"]
mod rows_tests;
