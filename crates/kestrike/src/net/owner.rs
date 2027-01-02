//! The owner endpoint: one cache facade, one registration and one attached volume serving authenticated GETs from fixed peers, each GET a fresh lookup whose right one volume read takes over, feeding the transfer core.
//!
//! Invariants owned by this module:
//!
//! - One [`Requests`] namespace owns the request table, wire bindings, retained
//!   outcomes and census. [`ServeCore`] schedules its GET records. Active and
//!   draining records consume the same peer share. Session replacement, send
//!   exhaustion, a HELLO refused at an exhausted epoch and close retire GET
//!   work before clearing namespace evidence.
//!
//! - GET reserves require positive `get_reserve` and `peer_get_reserve`, with `put.puts <= request_slots - get_reserve` and `put.peer_puts <= peer_requests - peer_get_reserve` validated by checked subtraction at start. PUTs count against both caps from admission until their records release, draining included. While every slot remains usable, a table-pressure refusal of a GET implies at least `get_reserve` live GET records, and a peer-share refusal implies at least `peer_get_reserve` GET records for that peer. Generation exhaustion retires a slot for good, reducing GET headroom by one, and the request census counts retired slots; a relaunch creates a fresh table. The reserves guarantee request-slot headroom alone: a GET admitted inside them still depends on its wire-slot binding, its generation and its lookup and read outcomes. Start provisions a read operation record and response buffers for every request slot the PUT cap leaves, `request_slots - put.puts`, which hold the GET reserve, and the serve core admits a GET only while the live GET records stand below the read-backed count, the lesser of the volume's read operation records and its response buffers over one read's, so every live GET's read has capacity and a GET past that count is refused `RequestPressure` whatever slots PUTs leave free. That count is one count over every peer's GET records: where `(peers - 1) * peer_requests + peer_get_reserve` passes it, the GETs of other peers can leave a peer fewer GETs than its reserve, and its GET is then refused with slots of its share free. A PUT's record starts no read and holds neither. Device-write and receive-pool limits apply independently; the PUT caps hold the reserves, and the request table's census counts every live and retired slot.
//! - BOUNDED: [`start`](Owner::start) checks the bundle and charges every key, PUT grant, session, request, PUT, event and receive-window structure once; a refusal returns the whole bundle with the budget unchanged. Each [`poll`](Owner::poll) handles at most one receive batch of `batch` datagrams, one storage tick, `batch` sends, `follow.wake` parked-GET visits and at most one maintenance call funded with at most `maintain_work` steps, and the hit path allocates nothing. The receive step is the part of a poll that handles its one receive batch. It carries at most `batch * MAX_PACKED_GETS` GET frames, and the poll handles all of them under each datagram's one receive lease, shedding and buffering none. After a call that reports no more work, the maintenance stage rests until a turn's `now_us` reaches [`MAINTAIN_REST_US`] microseconds past that call's, so a caller passes advancing turn times; the events [`MAINTAIN_REST_US`] names end the rest, so the next call sees the change.
//! - The bundle is coherent: the facade, the registration and the volume serve one storage, the read path admits a [`FragmentGeometry`], every request slot the PUT cap leaves has a read operation record, and the response pool holds two whole buffers, plus one for each command the volume reads ahead, for each of those slots. The integrator dedicates the read-response pool and the volume's read operation records to this owner, which start checks: no response buffer is borrowed and no read of the volume is live at that moment; under that condition, with the live GET records held to the read-backed count, a request's read is never short of its backing.
//! - Every received frame is parsed with its datagram's truncation flag, authenticated under its peer's key, and admitted by the session table before it changes request state. A packed datagram is 2 to [`MAX_PACKED_GETS`] canonical GET frames back to back, each under its own session sequence and tag. The owner takes the packed path for a leased datagram from a configured peer with a clear truncation flag whose length is 2 to [`MAX_PACKED_GETS`] whole 192-byte chunks and whose every chunk's kind byte says GET. That shape test reads the metadata, the length and the kind bytes alone, before any parse, and each chunk then goes as one frame to [`parse`], the check a lone datagram meets. Its frames are handled in byte order in the receiving poll, each to its end before the next, through the lone GET path: parse, the frame's own tag, session admission, the serve core and the read start. A frame that fails a check is dropped alone under the reason a lone datagram of the same bytes gets, and later frames continue. Every other datagram takes the path of a lone datagram, where the parse refuses whole an untruncated datagram from a configured peer whose first kind byte says GET and that holds more than [`MAX_PACKED_GETS`] frames, has a ragged length or has a later chunk of another kind.
//! - Two accounts hold while no turn unwound. Every datagram the transport reports received is counted once: as handled, or as dropped under the one [`DropReason`] of the first check it failed on its kind's path, and [`OwnerReport::dropped`] moves with that reason's counter. A slot the transport counted and left empty, and every datagram it reports past the slots it was given, count as [`DropReason::Vacant`], so `received == handled + dropped`; a packed datagram counts as handled once it passes the shape test. Every frame of a packed datagram moves exactly one frame account: [`OwnerReport::get_frames`] when it reaches the serve core, or [`OwnerReport::packed_dropped_by`] under the reason of the first check it failed.
//! - Receive windows: each frame of a receive step is a lone datagram or one frame of a packed datagram. Each has one ordinal, which ascends across the step, and its own key and tag slot in the window. When the turn reaches a frame outside a window, it takes the contiguous run of eligible GET frames from that frame, lone or packed and across datagram boundaries, at most `C = min(batch, BatchMax)` of them, with `BatchMax` zero when the storage has no index. An eligible GET is a frame of a packed datagram, or a leased datagram from a configured peer, that parses as a GET under its truncation flag; parsing checks the frame's structure and header CRC, and authentication runs when the frame is handled. A run of two or more is a window: the turn copies its keys and prepares their lookups, deriving each key's route once and hinting each search's first lines, then computes the tag under its peer's key of each frame whose principal is that peer's and whose key epoch is the ring's, up to four frames' hash chains interleaved, four while four frames remain and then the last three, two or one, while the hinted lines arrive, and stages the lookahead's first positions once the tags are done. A frame that fails those checks keeps no tag of its own, the other frames of its group hash two together or alone, and its authentication refuses it on the same checks before comparing a tag. Preparation only reads, hashes and hints; a frame's own handling takes any session, request, pin, credit, right, buffer or command it needs. Every frame of the window is handled at its own ordinal in receive order, so authentication, which compares the tag computed for the frame, session admission, request state, lookup, read start and refusal complete for one frame before the next begins. A GET looks up when the transfer core turns it into a read; its lookup starts from the route prepared for its ordinal when the prepared key equals its authenticated key, and validates and reserves as an unrouted lookup does. A GET frame outside a window, in a run of one or under a capacity below two, is prepared as a window of one key when `lookup_work` covers `AHEAD`: the turn derives its route and hints its summary and bucket lines once it has parsed, ahead of its authentication, stages it once its tag has verified, which hints the lines of the slot its bucket names, and takes its entry on either outcome of the authentication, so the lookahead is empty when its handling ends. A `lookup_work` below `AHEAD`, one lookup's guard bundle and hash charge, forms no window and prepares no GET: a GET that reaches its lookup on an open storage is refused `Contended` there, before its key is hashed. The first ineligible frame ends a run and a window ends at its capacity; the next run starts at the following frame, so a batch above `BatchMax`, or a packed datagram of more frames than `C`, can yield successive windows in one receive, each a run of two or more eligible frames, and a last frame without a neighbor is prepared alone. Bare-frame pairing and the PUT DATA group stay indexed by receive slot, and the check that takes a pending PUT DATA group before a frame that would age it out runs before each frame with that frame's own sequence. Each frame's handling takes or replaces its own entry, so a handled window leaves the lookahead empty. A frame is parsed at most three times however runs form: at most once by a scan that started at an earlier frame, at most once by the scan that starts at it, and at most once when it is handled. A scan that starts at a frame of a packed datagram keeps each frame it parses from that datagram, and the handling of a kept frame reads it in place of a parse, so a frame of a packed datagram that parses is parsed once when the scan that reaches it first starts in its own datagram, and twice when the window of an earlier datagram holds it.
//! - A GET completes its lookup before starting its read, and the read takes over the lookup's right through the volume's key read, which reserves no lease credit, so lookup protection ends before any wait or send. A lookup that proves the key missing joins the key's fill in progress within the follower caps, and the GET parks as the [`parked`](super::parked) module states until the turn's wake pass starts its read of the published version or ends it. Each read is bound to the request that started it; the read takes a further command only when the transfer core asks for one, a request that ends cancels its read, and a request's slot and peer share are released only once [`Volume::read_drained`] proves its read drained, every device reference to its chunks returned, and its ERROR, if any, was sent or cleared. Each turn drops the chunks whose last device reference returned before it releases drained requests and grants read commands, so a device's return alone lets a read continue and a request drain. A turn reaps only when the read-response pool counted a last-reference return since the previous reap, because a retained chunk a device reads becomes droppable only through such a return. The pass that cancels ended requests' reads runs only when a request ended since its last pass, the grant pass runs only on the first turn and after a read start that wants a command, an ACK, a chunk's delivery, a reap or a refused or merged grant, and the wake and detach pass runs only while a GET is parked and a parked GET is owed a visit, a check of its fill is under way or due, the read admission changed, or a PUT's fill departed; on any other turn each of the four passes costs a few counter or flag checks, whatever the number of live reads and parked GETs.
//! - Lookup errors, read refusals and read statuses map to one fixed wire status each; a refusal that a correct owner never sees counts as a defect and answers `OwnerUnavailable`, and a lost volume closes admission for later GETs and PUT BEGINs; a turn that unwound refuses later GETs and PUT BEGINs `OwnerUnavailable` while every read keeps its custody, and the next turn, re-key or close first returns the receive leases it left unhandled and empties the lookahead.
//! - After device loss, a CONFIRM leaves session state unchanged, the owner drops its READY, bootstrap and ownership replies, and a send round sends only ERROR and PUT ERROR frames.
//! - An observed change of the serving authority's state or token retires every peer's buffered work, and one reply outlasts one such change: on the step from `Recovering` to `Serving` under one token, equal in every field, a waiting CHALLENGE that names its peer's pending handshake's epoch, nonces and caps stays in the peer's reply slot with its echo, and the waiting count equals the occupied slots behind the step. The reply round treats it as any waiting reply. It sends it only at a visit that a control credit pays for, behind its admission under that serving token. A spent control budget, a closed window, and a send of which the transport takes no frame, one whose recovery is due among them, each leave it in its slot for a later poll. A send that the transport ends with any other error counts as a failed send and frees the slot unsent, and an admitted visit that finds the device lost drops it unsent. Under a closed window the round visits no slot, so the reply stays there unsent, behind a lost device too, until a retirement frees it or an admitted visit reaches it.
//! - A turn runs in order: the transport's device returns, closed or not; the PUT core's per-turn command and copy budgets; receive, authenticate and control; GET then PUT deadlines; cancels of ended requests' reads; the wake and detach pass over parked GETs, a pass in which a parked GET leaves ending the maintenance rest; device-returned chunks; read grants; one storage tick; its verified events; the fragments the receive step set aside behind a GET, with the verdicts that stand; PUT progress, then the flush of the payload runs that wait, then PUT ACKs; replies, then a data round across requests that stages each visited request's frames in a bounded burst, and behind that send the offer of each kept INVALIDATED to its asker's reply ring, or the volume's close once the owner closed; drains; the egress control step when due; a released PUT or a PUT admitted as a run waiter under the cap ending the maintenance rest and a lost volume seen by the PUT core closing admission; then maintenance. Taking the returns first lets this turn's ACKs, reap, drains and grants see every return this turn's reclaim collected. A turn whose reclaim recovered the transport's device and left it open ([`Datagrams::recovered`]) ends behind the returns where the turn before it did not end so: it begins no turn of the PUT core, receives, ticks and sends nothing, and the next turn runs at a time read behind the recovery's pause. Where the turn before it did end so, the turn goes on through every stage at its `now_us`, read before its own recovery's pause, so of any two turns in a row at least one runs the stages.
//! - A frame the owner offers to a transport whose recovery is due is not consumed. Such a transport answers each send with [`DatagramError::RecoveryDue`], as the burst logic does behind a post whose frame its device may hold: it took no frame, posted none and takes none until the recovery ran, which a later turn's device returns run. The owner reads the answer as a send of which the transport took no frame and counts no failed send for it: a control reply stays in its slot, an ownership reply returns to its queue, and the data round ends there with its frames from that one on staged and none of them settled. The refusal spends no send sequence: the frames of a data round's first call and a bound ownership reply give the sequences they took back to their sessions, while a CHALLENGE, a READY and an unbound HOLDER carry the sequence they echo and take none. The owner keeps such a frame while it is still eligible and offers it again at a later poll behind the recovery, under that poll's own checks, which is no promise that it leaves: the turn whose device returns ran the recovery and left the transport open ends behind them and sends nothing, so a frame that waited leaves in a later poll at the earliest, and a spent budget, a closed serving window, a full ring, a deadline, a device loss, a retirement or an ended session can each stand before the offer. The frame of the uncertain post itself is the transport's, counted sent, and its peer's retry covers it where the device did not send it.
//! - A turn's send round stays within `batch` whatever the transport takes: the ownership reply and the bootstrap replies share the control credits, at most half of `batch`, one datagram a call, in an order of precedence that alternates from one send round to the next, and the data round stages at most what they left of `batch`. A control reply of whose send the transport takes no frame and reports no error does not end the batch: it stays whole where it waited, in its queue or its slot, and its visit is charged as a sent reply's, so it can spend a credit another peer's reply then waits a turn for. One that the transport refuses as recovery due ends the batch there, since nothing leaves ahead of the recovery, and the next round of its class starts at that reply. After a turn in which a control reply takes a send and the transport accepts zero frames of the data round's offer, the next turn's data round leads with the whole batch. A serving window that refuses the bootstrap round at the sample its precheck reads ends the turn's bootstrap replies and its data; the turn's ownership reply is still visited where the owner does not serve, so a reply bound to no tenure answers there. A bootstrap reply's own denied admission, or that of an ownership reply bound to the tenure, ends the batch there with no further visit, and the next bootstrap round resumes at the reply it denied. A data round the window denies, at its grant or ahead of a transport call, settles the frames through the last datagram a failed call was charged to, which the round's failure rule consumes, and no frame behind it, so each reply behind it stays in its ring.
//! - Local fills, publishes and invalidations reach the volume and storage only through the owner's forwarding methods, and [`shutdown`](Owner::shutdown) releases the volume only after the owner closed, every request was released and the volume quiesced.
//! - `NoAckBeforeAuthoritative`: [`Owner::cover_commit`] ends an INVALIDATE entry when it applies a successful reply for a write that carried the entry or committed its page as saturated. [`Owner::cover_answers`] acknowledges each ended entry by queuing INVALIDATED. When the reply ring is full, the owner retains the reply offered by [`Owner::cover_answers`] or, for a repeated INVALIDATE, by [`Owner::hold_invalidation`]. A page write carries an entry only behind its removal and, where REMOVED-STAYS-OUT makes the entry wait for that removal's record, behind the record's durable block, so the commit that ends such an entry follows both.
//! - REMOVED-STAYS-OUT: The owner queues INVALIDATED for an entry, and appends a local entry to the acknowledged entries, only once each object that its own removal for that entry ended and recorded is kept out of a later start. An object is kept out where the page value that the tenure's acknowledged write or fence set excludes its stored key and version by the rule a warm load applies ([`Fencing::acknowledged_excludes`]), which each page value that ends the entry does for the entry's own key at version 0 and at every version inside its interval, or where the block of its REMOVE record lies below the durable end of the tenure's journal ([`Storage::recording`](crate::storage::Storage::recording)). [`Owner::awaited`] finds, at the removal, the record that an entry waits for: that of a nonzero version outside the interval or of another key's object under the same fingerprint. The entry's pair then stands with the pairs that await their removal, ahead of every page write, and a second INVALIDATE of the entry joins it; [`Owner::remove_waiting`] sends the block ahead of its flush interval and hands the pair to the page writes once the block is durable. Where the block can never become durable and where a waiting pair is dropped, the removed object is out of memory with no durable record, so a repeat would find nothing resident: the owner then acknowledges no INVALIDATE for the rest of the tenure ([`Owner::refuse_mutations`]). The rule covers the removal of each INVALIDATE that the owner holds as a pair. It covers no object that an eviction or a replacement ended ahead of the INVALIDATE, and not the removal of a repeat that COMMITTED-REPEAT answers in its call: that removal can end a nonzero version at or below the interval's high end that was filled behind the first answer, and another key's object under the same fingerprint, and the repeat is answered with the record unwritten.
//! - COMMITTED-REPEAT: [`Owner::hold_invalidation`] treats an unmatched wire INVALIDATE as a repeat when [`Fencing::acknowledged_blocks`] confirms that the tenure's acknowledged page value blocks the entry. The repeat's removal leaves a version above the interval that the written page does not exclude ([`Fencing::spares`]), so it ends none that only a page still unwritten excludes.
//! - HELD-COVERED: The scan guard in [`Owner::hold_invalidation`] requires available coverage to cover every held entry at its low version.

// The tests of this module and of the modules below it build in the
// library's test target, where `net`'s own `unit_test!` would give them to
// `net_unit`: the plant runner runs a test of `owner::tests` there by name.
#[cfg(test)]
macro_rules! unit_test {
    ($($test:tt)*) => { $crate::library_unit_test! { $($test)* } };
}

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::task::Poll;

use crate::failover::records::StandbyWord;
use crate::index::Key;
use crate::storage::CacheVersion;
#[cfg(test)]
use crate::storage::checkpoint::PossiblyNamed;
use crate::storage::checkpoint::{StagedCheckpoint, UnitTerms, Units};
use crate::storage::page_coverage::{
    Cover, Entry as CoverageEntry, Fencing, Interval, PageReply, PageRequest, Withdraw, page_of,
};
use crate::storage::store::StoreError;
#[cfg(test)]
use crate::storage::store::{Client, Store, WatermarkLog};
use crate::storage::{
    AHEAD, AllocationId, ByteBound, Cache, ChecksApartRefusal, ControlRefusal, Disk, EngineBudget,
    EngineBudgetExceeded, Grant, Holder, JoinError, JoinedReadError, JoinedRefusal, KeyRead,
    KeyReadError, LookupError, Platform, Preparation, PreparedLookup, PutClass, ReadEvent, ReadOp,
    ReadRefusal, ReadStatus, Refusal, Registration, ValidatedChunk, Volume, WorkBudget,
};
use crate::storage::{
    Advance, CoverageError, ExtentLease, FillFailure, FillPublishError, HeaderMismatch,
    InvalidateError, Invalidation, MaintainDue, Maintained, Quiesced, ReadShape, ReceiveError,
    Recording, WritableFill, WriteProgress,
};
use crate::storage::{Encode, Encoded, NicHold, Panicked, UnitDone, UnitRefused, contain};

use super::auth::{
    AuthError, Authenticated, EntropyError, HeaderAuthenticated, KeyEntry, KeyError, KeyRing,
    TAG_LEN, nonce_from, os_entropy,
};
use super::body_check::{BodyCheckers, Checker, Job, Verdict};
use super::datagram::{
    DatagramError, Datagrams, HEADER_LEN, MAX_PACKED_GETS, Outgoing, Payload, PeerId, Received,
};
use super::frame::{
    AUTHENTICATED_LEN, DATA_DIGEST_LEN, Direction, FLAGS_AT, Foreign, Frame, Header, InRun,
    KIND_AT, Kind, Leader, MAX_SLOT_CAP, MAX_WINDOW, MacInput, PUT_AHEAD, REQUEST_AT, Status,
    accepted_put_data, canonical_put_data, encode, encode_with_body_crc, following_put_data, parse,
    principal_and_key_epoch, put_body_at, put_data_header, raw_count_and_flags, raw_sequence,
    same_upload, seal,
};
use super::geometry::{
    BUFFERS_PER_READ, FRAGMENT_LEN, FragmentGeometry, GeometryError, GeometryInputs,
    buffers_a_read, gets_backed,
};
use super::held::{Awaits, HeldPairs, Pair};
use super::hit_walk::Hits;
use super::namespace::{Operation, Route};
use super::pace::Shaper;
use super::packet::{PacketLease, PacketPool};
use super::parked::{Entry, FollowConfig, Parked, ParkedReport, joined_status};
use super::permit::PutPermits;
use super::put::{Claim, Departed, Place, Put, PutConfig, PutCore, PutLimits, next_set};
use super::requests::{RequestId, RequestTable};
use super::serve::{
    Asker, ChunkInput, Frames, GetOutcome, Manifest, Out, READ_ANSWER_US, ReadEnd, ServeConfig,
    ServeCore, WireRequest, header,
};
use super::served::{Request, Requests};
use super::session::{
    Admitted, Bootstrap, Caps, Opened, RekeyError, Role, SessionReject, Sessions,
};
use super::walk::{Lent, Session, Walks};

/// An owner's identity, caps, transfer timing and per-turn work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OwnerConfig {
    /// This owner endpoint's identifier, which every tag's domain names.
    pub endpoint: u32,
    /// This end's request-slot and window caps, met against each client's at bootstrap.
    pub caps: Caps,
    pub serve: ServeConfig,
    /// Datagrams one poll receives and sends at most.
    pub batch: u32,
    /// Retries one GET's lookup may make.
    pub lookup_retries: usize,
    /// `lookup_work` limits each GET lookup, including a join after a proved miss, and each PUT reservation call: the BEGIN grant, the PREPARE claim and revalidation, and each multi-extent placement call (one during PREPARE and one per progress turn until all extents are placed). A GET retains `Missing` when the join exhausts the remaining steps, which [`ParkedReport::work_exhausted`] counts.
    ///
    /// With joins on (`follow.followers` above zero) and an indexed storage whose largest fill table holds a record, start refuses a `lookup_work` below `F + 14 + 15 (1 + D)` by [`OwnerError::LookupWork`], whose documentation gives the terms: `F` is the records of the largest fill table of a shard ([`IndexConfig::fills`](crate::index::IndexConfig::fills)) and `D` the index's depth. Below that bound no join over the largest table succeeds. At or above it a join can still end on its budget: behind a dearer miss (a retried attempt pays its scan bound again, and each candidate of the key's chain two comparisons), behind a busy gate's further tries, over further records of the key's fingerprint, each one comparison, or through the mapping walk that a departed publication newer than every live upload asks.
    pub lookup_work: usize,
    /// Table slots shared by the owner's operation records.
    pub request_slots: u32,
    pub peer_requests: u32,
    /// Live PUTs, active and draining, leave at least `get_reserve` request slots available to GETs: `put.puts` must be at most `request_slots - get_reserve`. `get_reserve` must be positive and at most `request_slots`. Each retired request slot reduces this headroom by one.
    pub get_reserve: u32,
    /// A peer's live PUTs leave at least `peer_get_reserve` slots of its share available to its GETs: `put.peer_puts` must be at most `peer_requests - peer_get_reserve`. `peer_get_reserve` must be positive and at most `peer_requests`. Each reserve bounds its own PUT cap, so `get_reserve` may be below the sum of the peers' reserves, and the peers' GETs share the table as every peer's operations do. Their GET records share the owner's read-backed count too: a peer's reserve stays read-backed while `(peers - 1) * peer_requests + peer_get_reserve` is at most that count, which start leaves unchecked; past it, other peers' GETs can leave a peer fewer GETs than its reserve.
    pub peer_get_reserve: u32,
    /// To reserve slots for a peer's PUTs, GET admission requires that the peer hold fewer than `peer_requests - peer_put_reserve` GET records or that a common place be free. Start requires `peer_put_reserve <= peer_requests - peer_get_reserve`.
    pub peer_put_reserve: u32,
    /// A peer that holds `peer_requests - peer_put_reserve` GET records may use a free common place for each further GET. Releasing a GET record that occupies a common place frees that place. To preserve each peer's own GET places when `common_gets > 0`, start requires both `put.peer_puts <= peer_put_reserve` and `peers * (peer_requests - peer_put_reserve) + common_gets + put.puts <= request_slots`.
    pub common_gets: u32,
    /// The owner's maintenance stage spends up to `maintain_work` work steps in each storage maintenance call; at zero the stage makes no call. When `put.puts > 0`, start requires maintenance watermarks on the storage's volume ([`NoWatermarks`](OwnerError::NoWatermarks)) and either a positive `maintain_work` or [`caller_maintains`](Self::caller_maintains) set ([`NoMaintainer`](OwnerError::NoMaintainer)). At any `put.puts`, start returns [`Maintenance`](OwnerError::Maintenance) for a positive `maintain_work` below the storage's maintenance minimum.
    pub maintain_work: usize,
    /// Setting `caller_maintains` commits the caller to invoking [`Storage::maintain`](crate::storage::Storage::maintain), or the certification and slot service calls that return retired slots, throughout the tenure. The owner checks the flag only at start and requires it when `put.puts > 0` and `maintain_work == 0`.
    pub caller_maintains: bool,
    /// When set, a maintenance call takes the storage's maintenance minimum while the volume has room, and `maintain_work` steps under need: the last call's report reads the volume in need ([`OwnerConfig::need`]), or a PUT waits for room. When clear, every call takes `maintain_work` steps.
    pub maintain_by_marks: bool,
    /// The most uploads live beside which the owner holds a longer body's fragments from the checking threads until the turn has rung for its write commands. With more live, fragments come in nearly every turn and their acknowledgments would wait for the hold's end. At zero each turn hands its fragments over as it takes them.
    pub held_uploads: u32,
    pub put: PutConfig,
    /// Caps on GETs parked behind a fill in progress and the wake pass's per-turn visits.
    pub follow: FollowConfig,
}

impl OwnerConfig {
    /// The part of a maintenance mark under which a volume stands in need: a count under one part in `MAINTAIN_LINE` of its mark is under the line.
    pub(crate) const MAINTAIN_LINE: u64 = 2;

    /// What an open maintenance call's `report` says of the volume's need, or `None` for a call whose Headroom stage read no domain, which leaves the last reading standing. The volume stands in need under a line of its marks: its free slots under one part in [`MAINTAIN_LINE`](Self::MAINTAIN_LINE) of `min_free_slots`, or its free units beyond the builders' escrow under that part of `low_units`. The line lies under the marks themselves because the eviction of a full volume holds it at its marks: it evicts where a count falls under its mark and stops where the count meets it. The volume also stands in need where the call's Headroom stage ended unfinished with no victim: the hand's allowance ended on residents a read had marked, the window passed slots, or a commit met a busy shard.
    pub(crate) fn need(report: &crate::storage::MaintainReport) -> Option<bool> {
        let domain = report.domain?;
        let free_units = domain.free_units.saturating_sub(domain.escrow_units);
        let under = (domain.free_slots as u64)
            < (domain.min_free_slots as u64).div_ceil(Self::MAINTAIN_LINE)
            || free_units < domain.low_units.div_ceil(Self::MAINTAIN_LINE);
        let empty_handed = report.evicted == 0 && report.headroom.ran && !report.headroom.done;
        Some(under || empty_handed)
    }

    /// The steps that fund one maintenance call: `least`, the storage's maintenance minimum, while the caps go by the marks and `pressed` is false, and `maintain_work` otherwise.
    pub(crate) fn maintain_steps(&self, least: usize, pressed: bool) -> usize {
        match self.maintain_by_marks && !pressed {
            true => least,
            false => self.maintain_work,
        }
    }

    fn common_fits(&self, peers: u16, get_places: u32) -> bool {
        let own = u64::from(peers) * u64::from(get_places);
        self.common_gets == 0
            || self.put.peer_puts <= self.peer_put_reserve
                && own + u64::from(self.common_gets) + u64::from(self.put.puts)
                    <= u64::from(self.request_slots)
    }

    fn reserves_fit(&self) -> bool {
        let fits = |reserve: u32, slots: u32, puts: u32| {
            reserve > 0 && slots.checked_sub(reserve).is_some_and(|room| puts <= room)
        };
        fits(self.get_reserve, self.request_slots, self.put.puts)
            && fits(
                self.peer_get_reserve,
                self.peer_requests,
                self.put.peer_puts,
            )
    }
}

#[cfg(test)]
#[path = "owner_tenure_tests.rs"]
pub(crate) mod tests;

#[cfg(test)]
#[path = "owner_loss_grant_tests.rs"]
mod loss_grant_tests;

#[cfg(test)]
#[path = "owner_kept_reply_tests.rs"]
mod kept_reply_tests;

#[cfg(test)]
#[path = "owner_reply_round_tests.rs"]
mod reply_round_tests;

#[cfg(test)]
#[path = "owner_round_tag_tests.rs"]
mod round_tag_tests;

#[cfg(test)]
#[path = "owner_body_run_tests.rs"]
mod body_run_tests;

#[cfg(test)]
#[path = "owner_seats_tests.rs"]
mod seats_tests;

#[cfg(kani)]
mod verification {
    use super::{OwnerConfig, PutConfig};
    use crate::net::parked::FollowConfig;
    use crate::net::serve::ServeConfig;
    use crate::net::session::Caps;

    /// Over symbolic slots, shares, reserves and PUT caps: the reserves fit
    /// exactly when each reserve is positive and at most its slots, and the
    /// PUT caps leave at least the reserves free. The reserve tests show
    /// the admitted configurations' GETs inside those reserves at runtime.
    #[kani::proof]
    fn the_reserves_fit_exactly_when_the_put_caps_leave_them_free() {
        let (request_slots, peer_requests): (u32, u32) = (kani::any(), kani::any());
        let (get_reserve, peer_get_reserve): (u32, u32) = (kani::any(), kani::any());
        let (puts, peer_puts): (u32, u32) = (kani::any(), kani::any());
        let config = OwnerConfig {
            endpoint: 1,
            caps: Caps {
                slots: 1,
                window: 1,
            },
            serve: ServeConfig {
                retry_us: 1,
                attempts: 1,
                linger_us: 1,
                rate_per_sec: 1,
                burst: 1,
                slots: 1,
                replies: 1,
                max_wait_us: 1,
            },
            batch: 2,
            lookup_retries: 1,
            lookup_work: 1,
            request_slots,
            peer_requests,
            get_reserve,
            peer_get_reserve,
            peer_put_reserve: 0,
            common_gets: 0,
            maintain_work: 0,
            caller_maintains: false,
            maintain_by_marks: false,
            held_uploads: 0,
            put: PutConfig {
                puts,
                peer_puts,
                small_puts: 0,
                peer_small_puts: 0,
                run_waiters: puts,
                run_wait_us: 1,
                get_backlog: u32::MAX,
                commands: 1,
                command_bytes: 1,
                window: 1,
                copy_bytes: 1,
                publish_tries: 1,
                publish_work: 1,
                ahead: 0,
                ahead_large: 0,
            },
            follow: FollowConfig::OFF,
        };
        let fits = config.reserves_fit();
        let expected = get_reserve > 0
            && get_reserve <= request_slots
            && u64::from(puts) + u64::from(get_reserve) <= u64::from(request_slots)
            && peer_get_reserve > 0
            && peer_get_reserve <= peer_requests
            && u64::from(peer_puts) + u64::from(peer_get_reserve) <= u64::from(peer_requests);
        assert_eq!(fits, expected);
        kani::cover!(fits && puts > 0 && peer_puts > 0);
        kani::cover!(!fits && get_reserve > 0 && get_reserve <= request_slots);
    }
}

/// The storage parts an owner consumes: the one facade, one registration and the attached volume.
pub struct Bundle<'s, 'a, P: Platform, D: Disk> {
    pub cache: Cache<'s, P>,
    pub registration: Registration<'s, P>,
    pub volume: Volume<'s, 'a, P, D>,
}

/// Why an owner did not start; the bundle comes back whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnerError {
    /// The facade, the registration and the volume serve different storages.
    Foreign,
    /// The slot or window cap lies outside what a bootstrap frame carries.
    Caps,
    /// The read path admits no fragment geometry.
    Geometry(GeometryError),
    /// The request slots no PUT's record holds, `slots - puts` of the configuration's `request_slots` and `put.puts`, need more read operation records, or more response buffers, at two per slot plus one for each command the volume reads ahead, than the volume has.
    Capacity {
        slots: u32,
        puts: u32,
        read_ops: u32,
        buffers: u32,
    },
    /// Response buffers were already borrowed, or a read of the bundle's volume still holds a read operation record.
    Borrowed,
    /// The maintenance stage's work is positive but below the storage's maintenance minimum, so every call on the open storage refuses `BudgetExhausted`.
    Maintenance {
        minimum: usize,
    },
    /// With `put.puts > 0`, start requires maintenance watermarks on the storage's volume. Without watermarks, [`Storage::maintain`](crate::storage::Storage::maintain) returns [`NotConfigured`](crate::storage::MaintainError::NotConfigured), so the owner's maintenance stage returns no retired slot.
    NoWatermarks,
    /// With `put.puts > 0` and `maintain_work == 0`, start requires `caller_maintains` because the caller must make the calls that return retired slots.
    NoMaintainer,
    /// The batch is below two, which bootstrap replies and the transfer core share, or the batch and the transport's posted receive ring together exceed the receive pool's control reserve.
    Batch,
    /// The peers number zero or more than `u16::MAX`, the request slots are zero or above the table's maximum, the per-peer share is zero, the peers' shares exceed the slots, the serve slots fall below the caps' slot count, or `config.serve.replies` is zero, above `2^31`, or above `u32::MAX` entries over the peers, the bounds of the reply rings' arithmetic.
    Requests,
    /// `config.serve.replies` specifies fewer than the required `floor` reply-ring entries.
    ReplyRing {
        replies: u32,
        floor: u32,
    },
    /// One of these PUT limits is out of range:
    /// - the peers' PUT shares exceed `put.puts`;
    /// - `put.puts` exceeds the request slots;
    /// - `put.puts` times `put.window` exceeds the receive pool's data cap;
    /// - `put.publish_tries` or `put.publish_work` is zero, at any `put.puts`;
    /// - `put.commands` is zero and the volume's `write_join` is nonzero;
    /// - with `put.puts` positive, the request slots pass 65,535, the most uploads whose write commands the volume counts apart, `put.commands` is zero, `put.get_backlog` is zero, the volume's write share (its queue depth less the read, metadata and reservation shares) numbers fewer than the peers, `put.command_bytes` is below one segment, `put.copy_bytes` is below two maximum datagrams, or `put.window` lies outside `1..=MAX_WINDOW`.
    Puts,
    /// `put.puts` is positive and `put.run_waiters` lies outside `1..=put.puts`.
    RunWaiters {
        run_waiters: u32,
        puts: u32,
    },
    /// `put.puts` exceeds `capacity`, the storage's pooled fill capacity: the lesser of its fill records `sum(F[s])` and half its lease limit, two lease credits per fill. When half the lease limit is the lesser, the refusal is on lease credits, which the fills' reservations take. Passing bounds `put.puts` by `sum(F[s])`, which every BEGIN at the PUT cap finding a record requires; each BEGIN draws from its key's shard, sized by [`IndexConfig::fills`](crate::index::IndexConfig::fills).
    FillCapacity {
        puts: u32,
        capacity: usize,
    },
    PutBuffers {
        class: PutClass,
        buffers: u32,
        needed: u32,
    },
    /// `put.puts` is positive, the volume carries watermarks, and `low_units` lies below `floor`, the [`structural_floor`](crate::storage::ValidatedConfig::structural_floor) of `put.puts`, or `floor` is the error that method returns. At the floor, while every eviction counted in `in_flight_units` also counts toward `retired_units`, a read whose units rule is not short keeps at least `put.puts × Cmax + 1` units claimable for every claim that passes the retired-pressure check.
    ///
    /// The check counts `put.puts` alone. Local fills claim against the same clean reserve, so a deployment that streams them beside PUTs sizes `low_units` from the floor of their sum.
    WatermarkFloor {
        low_units: u64,
        floor: Result<u64, crate::storage::ConfigError>,
    },
    /// `get_reserve` is zero or above `request_slots`, `peer_get_reserve` is zero or above `peer_requests`, `put.puts` exceeds `request_slots - get_reserve`, or `put.peer_puts` or `peer_put_reserve` exceeds `peer_requests - peer_get_reserve`.
    GetReserve,
    /// `common_gets` is positive, and either `put.peer_puts` exceeds `peer_put_reserve` or `peers * (peer_requests - peer_put_reserve) + common_gets + put.puts` exceeds `request_slots`.
    CommonGets,
    /// Joins are on and a follower cap or the wake allowance is zero.
    Followers,
    /// Joins are on and `serve.replies` lies below `follow.peer_followers`: a peer's reply ring has fewer entries than the GETs that cap lets one peer hold parked, so the PARKED answers of that many GETs alone can fill it, and an answer that finds it full drops. The check compares the two values alone. It reads the cap as configured, also where `follow.followers` or the peer's request share holds a peer's parked GETs below it, and it leaves unchecked the room for the other replies the ring holds, the entries that emptied answers keep until the ring's head passes them, and the ring's drain.
    ParkedAnswers {
        replies: u32,
        peer_followers: u32,
    },
    /// Joins are on and `lookup_work` lies below `minimum`, the least work under which a GET's lookup proves its key missing and its join over the storage's largest fill table succeeds. Under less no GET joins a fill of that table's shard: the join of a joinable fill there runs out of the work unless a busy or poisoned gate, a malformed table or a reached cap ends it first, and the GET then ends `Missing` behind its proved miss. With `F` the records of that table and `D` the index's depth, `minimum` is `F + 14 + 15 (1 + D)`, the least proved miss and the least join over the table:
    /// - the miss's guard bundle (6) and hash pass (1), one attempt's scan bound of `1 + D` visits and `14 (1 + D) + 2` comparisons, and the two comparisons of the bracket that confirms absence: `11 + 15 (1 + D)`;
    /// - the join's one gate try, one visit for each record of the table, one comparison for the key's own upload and one update of the fill's observer count: `F + 3`.
    ///
    /// `F` is a shard's own figure, and the largest sets the bound for every shard, one with a smaller table included; the miss's term is one figure for the whole index and grows with the depth alone. A storage without an index, or one whose fill tables hold no record, joins nothing and is refused nothing here.
    LookupWork {
        minimum: usize,
    },
    Keys(KeyError),
    /// The PUT grant names a principal outside the peers, or one principal twice.
    Permits(KeyError),
    Entropy(EntropyError),
    Budget(EngineBudgetExceeded),
}

impl std::fmt::Display for OwnerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ReplyRing { replies, floor } => write!(
                f,
                "serve.replies is {replies}, below {floor}: a peer's reply ring holds one reply for each PUT the peer can hold (put.peer_puts), one PARKED answer for each GET the peer can hold parked behind fills and one for each {} further GETs it can have waiting on reads at once, the GETs counted over the least of the read-backed count and of peer_requests with common_gets and caps.slots less those PUTs",
                super::serve::READ_ROUNDS
            ),
            other => write!(f, "{other:?}"),
        }
    }
}

/// The bytes [`Owner::start`] charges, by part, in charge order: the key ring and PUT grants, the request table and the turn's scratch (receive slots, send headers, reply slots, bound reads, parked GETs, events, the receive window, the INVALIDATE queue and the INVALIDATED answers kept for a full reply ring), the session table, the namespace's wire slots, the GET scheduler's timers, pacing, reply rings and window checksums, and the PUT core's lanes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OwnerCharges {
    pub(crate) keys: usize,
    pub(crate) request_table: usize,
    pub(crate) sessions: usize,
    pub(crate) wire_slots: usize,
    pub(crate) serve: usize,
    pub(crate) put: usize,
}

impl OwnerCharges {
    /// The owner's budget share: every part, or `None` past `usize`.
    pub fn total(&self) -> Option<usize> {
        [
            self.request_table,
            self.sessions,
            self.wire_slots,
            self.serve,
            self.put,
        ]
        .into_iter()
        .try_fold(self.keys, usize::checked_add)
    }
}

/// Why the owner dropped a received datagram: the first check it failed on its kind's path. A refused frame of a
/// packed datagram takes the same reasons. `Declined` stays the last reason, which [`DropReason::COUNT`] counts from,
/// and each reason's discriminant is its index in [`OwnerReport::dropped_by`] and
/// [`OwnerReport::packed_dropped_by`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropReason {
    /// It arrived from no configured peer.
    NoPeer,
    /// The transport counted it in a slot it left empty, or past the slots it was given.
    Vacant,
    /// It carries the transport's truncation flag, which the frame parse refuses first.
    Truncated,
    /// The parser returns `FrameError::Version` when the frame's version field differs from [`VERSION`](super::VERSION).
    Version,
    /// It fails another frame parse check, or its ownership body does not decode.
    Malformed,
    /// The key ring refuses the datagram under its peer's key at one of the checks [`AuthError`] names: principal,
    /// key epoch or tag.
    Unauthenticated,
    /// The session table refuses it.
    Session,
    /// Its kind is one the owner role does not take.
    Kind,
    /// It is a PUT DATA frame whose body crc fails.
    Body,
    /// A handler exit or the PUT core refused it. The CONFIRM token check and the PROBE queue and shard checks run
    /// before session admission, so they name this reason even when the session table would also refuse the frame;
    /// a WHO HOLDS meets the same queue and shard checks and takes no session admission. Among the exits, by kind:
    /// - HELLO: the session table took it and its peer has no reply slot.
    /// - CONFIRM: no serving token, or one that admits no reply; after session admission, a repeat CONFIRM under
    ///   another tenure, or a peer with no reply slot.
    ///   Volume loss at grant ends admission for the rest of the attach.
    /// - WHO HOLDS and PROBE: an ownership answer already queued for its peer, or no serving token for its shard;
    ///   for a PROBE after session admission, a session bound to another tenure, or a named tenure at or above the
    ///   owner's.
    /// - INVALIDATE, after session admission: mutation is closed, its peer holds no permit, or the owner cannot
    ///   hold its interval.
    /// - PUT DATA, after session admission and the body crc check: the PUT core refuses the fragment.
    /// - After session admission, PUT BEGIN, PUT PREPARE, and PUT CANCEL yield `Declined` when `header.flags != 0` and `put.ahead` is zero, or when [`PutCore::take`] returns `false`.
    Declined,
}

impl DropReason {
    /// The number of reasons, for a counter per reason.
    pub const COUNT: usize = Self::Declined as usize + 1;
}

/// Counters over the owner's life, beside `capture_lost`, which reads a count of the storage's pool, and
/// `maintenance_evicted` and `maintenance_expired`, which read the storage's totals of evictions and of expiries.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OwnerReport {
    /// Datagrams the transport reported received, each counted once in `handled` or `dropped` while no turn has
    /// unwound.
    pub received: u64,
    pub sent: u64,
    /// Datagrams that passed every owner drop check and reached their handler or the PUT core. A GET, ACK or CANCEL
    /// counts here whatever the serve core then does with it, and a PUT BEGIN, PREPARE or CANCEL whatever the PUT
    /// core does; those cores' reports count the outcome. A packed datagram counts here once it passes the packed
    /// shape test, whatever its frames then meet, even when every frame is refused.
    pub handled: u64,
    /// The total of `dropped_by`: datagrams from no peer, counted in an empty slot or past the transport's slots,
    /// truncated, unparseable, unauthenticated, refused by the session table, of a kind the owner does not take,
    /// PUT DATA whose body crc fails, or refused at an exit [`DropReason::Declined`] lists.
    pub dropped: u64,
    /// Dropped datagrams by reason, indexed by [`DropReason`]. A refused frame of a datagram that passed the packed
    /// shape test counts in [`packed_dropped_by`](Self::packed_dropped_by) and leaves this field as it is; that
    /// field's documentation gives the sum of the two.
    pub dropped_by: [u64; DropReason::COUNT],
    /// GET frames, lone or packed, that passed the frame parse, the tag check and session admission and reached the
    /// serve core, whatever the serve core then did with them.
    pub get_frames: u64,
    /// Datagrams that carried at least one frame `get_frames` counts: a lone GET datagram, or a packed datagram with
    /// such a frame. A turn that unwound inside a datagram leaves the frames it handled in `get_frames` and that
    /// datagram out of this count.
    pub get_datagrams: u64,
    /// `run_fragments` counts the PUT DATA frames for which `take_run` claimed a place.
    pub run_fragments: u64,
    /// Refused frames of packed datagrams by the reason of the first check each failed, indexed by [`DropReason`]:
    /// `Version`, `Malformed`, `Unauthenticated` or `Session`. Receive refusals by reason are
    /// `dropped_by[r] + packed_dropped_by[r]`.
    pub packed_dropped_by: [u64; DropReason::COUNT],
    /// Session-admitted frames whose wire generation names another operation's
    /// live record or retained row, including an expired row.
    pub wrong_operation: u64,
    /// Lookups whose object's first header named another key, answered `Missing`: a fingerprint's collision, or
    /// another key's record at the object's first extent, or the device answered the read from another extent.
    pub false_positives: u64,
    /// Read refusals a correct owner never sees, answered `OwnerUnavailable`.
    pub defects: u64,
    /// Chunks discarded because their read's request had ended or the owner closed.
    pub discarded: u64,
    /// Frames that failed to encode or tag, or that the transport failed.
    pub failed: u64,
    /// Maintenance calls the storage ran.
    pub maintained: u64,
    /// Maintenance calls the storage refused.
    pub maintenance_refused: u64,
    pub parked: ParkedReport,
    /// The last maintenance refusal's reason.
    pub last_maintenance_refusal: Option<crate::storage::MaintainError>,
    /// `maintenance_clock_unavailable` counts open maintenance calls that reported [`MaintainReport::clock_unavailable`](crate::storage::MaintainReport::clock_unavailable).
    pub maintenance_clock_unavailable: u64,
    /// `maintenance_contended` sums every open maintenance call's [`MaintainReport::contended`](crate::storage::MaintainReport::contended).
    pub maintenance_contended: u64,
    /// `last_certify_stall` holds the last open maintenance call's [`MaintainReport::certify_stall`](crate::storage::MaintainReport::certify_stall).
    pub last_certify_stall: Option<crate::storage::CertifyStall>,
    /// The tries of the capture mutex that the store lane's jobs lost, each kind apart, summed over the completions
    /// of the steps and the opens that this owner adopted.
    pub lane_lost: crate::storage::checkpoint::LostTries,
    /// The tries of the capture mutex that the takers on the owner thread found held, as the storage's pool counts
    /// them ([`PoolReport::capture_lost`](crate::storage::PoolReport::capture_lost)), read at the report. The pool
    /// counts from the storage's initialization, over every owner of it.
    pub capture_lost: u64,
    /// The longest gap between the starts of two successive turns, in microseconds of the turns' clock.
    pub poll_gap_max_us: u64,
    /// What the turn before the longest gap did.
    pub poll_gap_max_after: TurnSources,
    /// Gaps between successive turns' starts: entry `k` counts gaps of `2^k` to `2^(k+1)` microseconds, entry
    /// 0 also counts gaps under one microsecond, and the last entry every longer gap.
    pub poll_gaps: [u64; POLL_GAP_BUCKETS],
    /// What the owner held at the report.
    pub retained: RetainedCensus,
    /// `invalidations_full` counts calls to [`Owner::hold_invalidation`] that return `Contended` at
    /// [`INVALIDATIONS`] held pairs.
    pub invalidations_full: u64,
    /// `invalidations_unrecorded` counts calls to [`Owner::hold_invalidation`] that return `History` because
    /// `mutations_refused` is set or `invalidate` returns `History`.
    pub invalidations_unrecorded: u64,
    /// `maintenance_evicted` is the storage's saturating total of evictions at the report
    /// ([`MaintainTotals::evicted`](crate::storage::MaintainTotals::evicted)), a total since the owner's start
    /// where no call maintained its storage ahead of that start: one count is one object that a maintenance
    /// call's headroom stage removed as its victim, an object and not its units, with no key named.
    pub maintenance_evicted: u64,
    /// `maintenance_expired` is the storage's saturating total of expiries at the report
    /// ([`MaintainTotals::expired`](crate::storage::MaintainTotals::expired)), a total since the owner's start
    /// where no call maintained its storage ahead of that start: one count is one object that a maintenance
    /// call's sweep removed as expired, counted at the call that removed it and not where its lifetime ended or
    /// where a GET found it expired.
    pub maintenance_expired: u64,
}

impl OwnerReport {
    /// Each datagram and each packed frame dropped under [`DropReason::Version`] adds one, up to `u64::MAX`.
    pub fn other_version_frames(&self) -> u64 {
        let version = DropReason::Version as usize;
        self.dropped_by[version].saturating_add(self.packed_dropped_by[version])
    }
}

/// Entries of [`OwnerReport::poll_gaps`]. The last entry starts at `2^23` microseconds, about 8.4 s, so every
/// longer stall lands in one bucket.
pub const POLL_GAP_BUCKETS: usize = 24;

/// What one turn did: the counts it added to datagrams received, datagrams sent and PUTs published. A packed
/// datagram counts once in `received`, whatever the number of its frames.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TurnSources {
    pub received: u64,
    pub sent: u64,
    pub published: u64,
}

/// What the owner holds at one report.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RetainedCensus {
    /// Buffers of the read-response and receive-write pools that are not free, retired and quarantined ones
    /// among them.
    pub buffers: u32,
    /// Device commands the volume's table still owns: accepted, reserved by a submit whose driver call never
    /// returned, or cancelled and awaiting their terminal, a Report timed out at its deadline among the last.
    pub commands: u32,
    /// The reservation commands among `commands`, less each Report timed out at its deadline.
    pub reservations: u32,
    /// Receive-pool buffers that are not free: leased to the owner, posted to the device, or retired.
    pub packets: u32,
}

/// Microseconds of turn time the maintenance stage rests after the storage reported no more work. Ahead of that time a released PUT, a PUT admitted as a run waiter under the cap, a wake pass in which a parked GET leaves, a successful publication or invalidation the owner forwards, a replay that reaches `Live` and a resume that reopens admission end the rest. Changes the owner does not forward wait out the rest: an expiry, a fill attempt dropped outside the owner, a mark a lease drop parked, a reservation that leaves the volume short, and a placement that splits a free run into fewer whole charges each meet the next call by at most the rest, a deferral of [`MAINTAIN_PASS_TURNS`] turns, on a full volume of [`MAINTAIN_PASS_US`] microseconds or beside a longer body of [`MAINTAIN_BODY_US`], and the calls its stage needs to reach it. Lookups refuse an object from its deadline on. An expired object keeps its slot, its units and its index entry until a call's sweep reads the volume short or owes the index a pass.
pub(crate) const MAINTAIN_REST_US: u64 = 1_000;

/// An ended fill's publication, a PUT BEGIN or a fragment of a longer body can defer maintenance for at most this many consecutive turns, and such a fragment the checking threads' verdicts for at most as many.
pub(crate) const MAINTAIN_PASS_TURNS: u32 = 4;

/// A claimed fragment defers maintenance and the checking threads' verdicts only when its body has more than `SHORT_FRAGMENTS` fragments.
pub(super) const SHORT_FRAGMENTS: u32 = 2;

/// An ended fill's publication, a PUT BEGIN or a volume at its marks can defer maintenance only if fewer than this many microseconds of turn time have elapsed since the last turn that reached the stage.
pub(crate) const MAINTAIN_PASS_US: u64 = 15;

/// A longer body defers maintenance from its PUT READY to its last write command, for at most this many microseconds, and never this many behind the stage's last turn: one for each fragment of the largest body.
pub(crate) const MAINTAIN_BODY_US: u64 = 32;

/// A volume at its marks defers maintenance only while fewer than this many PUT PREPAREs came since the last turn that reached the stage. A full volume lacks one slot and its units behind each fill, so without the deferral every turn calls for the one victim.
pub(crate) const MAINTAIN_PASS_PREPARES: u32 = 8;

/// While the maintenance stage rests until a watermark moves, a turn reads the watermarks once this many microseconds of turn time have passed since the last read.
pub(super) const MAINTAIN_LOOK_US: u64 = 2;

/// The most consecutive turns of such a rest that pass the watermark read.
pub(super) const MAINTAIN_LOOK_TURNS: u32 = 4;

const STATISTICS_US: u64 = 1_005_000;
const SERVICE_US: u64 = 1_000;

/// The gate tries and work the planted aborting detach's invalidation takes.
#[cfg(test)]
const PLANT_TRIES: usize = 4;
#[cfg(test)]
const PLANT_WORK: usize = 1 << 12;

/// An owner holds up to this many distinct `(entry, asker session)` pairs awaiting page writes and INVALIDATED answers kept for a full reply ring, counted together.
pub const INVALIDATIONS: usize = 4096;

const ANSWERS_A_TURN: usize = 256;

/// Receive windows an owner prepared and the GETs they held, counted for tests.
#[cfg(test)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Windows {
    pub(super) prepared: u64,
    pub(super) gets: u64,
}

#[cfg(test)]
thread_local! {
    pub(super) static WINDOW_TAGS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Header-only frames, ACKs and PUT control frames, whose tags came from one paired computation.
    pub(super) static PAIRED_BARE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// PUT DATA frames passed to authentication as a group of three.
    pub(super) static TRIPLED_DATA: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(super) static OPENED_RUNS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// When `HELD_PLACES` is `Some`, `accept_data` queues claimed places for [`Owner::settle_held`].
    pub(super) static HELD_PLACES: std::cell::RefCell<Option<Vec<Place>>> = const { std::cell::RefCell::new(None) };
    /// Planted: a request is released while the device command of its read still holds its response buffers.
    pub(super) static RELEASE_UNDRAINED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    pub(super) static TURN_STEPS: std::cell::RefCell<Option<Vec<Step>>> = const { std::cell::RefCell::new(None) };
    pub(crate) static HOLD_VERDICTS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    pub(crate) static VERDICT_HELD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    pub(super) static VERDICTS_A_TURN: std::cell::Cell<usize> = const { std::cell::Cell::new(usize::MAX) };
    pub(super) static HAND_OVER_AT: std::cell::Cell<usize> = const { std::cell::Cell::new(HAND_OVER) };
}

#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Step {
    Turn,
    Published,
    Answered,
    Looked,
    Received,
    Offered,
    Handed,
    Verdicts,
    Hits,
    Progress,
}

#[cfg(test)]
fn step(step: Step) {
    TURN_STEPS.with(|steps| {
        if let Some(steps) = steps.borrow_mut().as_mut() {
            steps.push(step);
        }
    });
}

/// A read bound to the namespace table handle that started it.
#[derive(Debug, Clone, Copy)]
struct Bound {
    request: RequestId,
    op: ReadOp,
    /// The read delivered its `Done`.
    done: bool,
    /// The volume answered a grant `Exhausted`: the read's submitted commands reach its end, so the owner grants it no more.
    exhausted: bool,
    /// The owner asked the volume to cancel it.
    cancelled: bool,
}

#[derive(Debug, Clone, Copy, Default)]
struct Cost {
    bytes: u64,
    buffers: u32,
}

/// GETs of records up to `SMALL_BYTES` wait in their own list.
const SMALL_BYTES: u64 = 16_384;

/// An upload of `SMALL_BYTES` has at most `SHORT_BODY` fragments, because a first fragment shorter than [`FRAGMENT_LEN`] adds one.
const SHORT_BODY: u32 = (SMALL_BYTES / FRAGMENT_LEN as u64) as u32 + 1;

/// A GET that waits for a read seat: its request, its record bytes and, where the GET joined a fill and its read of the published version found no seat, that version's identity. Such a GET holds no right on the version while it waits, so the read its seat starts checks the identity against the object its lookup of the key finds.
type Waiter = (RequestId, u64, Option<AllocationId>);

/// `most` and `out` count reads, record bytes and response buffers, in that order. A read counts its record bytes while the drive holds it, and its place and its buffers until its request releases it.
struct Seats {
    most: (u32, u64, u32),
    out: (u32, u64, u32),
    span: u64,
    held: u32,
    waits: [VecDeque<Waiter>; 2],
    costs: Box<[Cost]>,
}

impl Seats {
    fn new(shape: &ReadShape, backed: u32, slots: u32) -> Self {
        let waiters = Self::waiters(shape, slots);
        Self {
            most: (
                backed,
                shape.get_bytes.unwrap_or(u64::MAX),
                shape.response_buffers,
            ),
            out: (0, 0, 0),
            span: u64::from(shape.read_windows) * u64::from(shape.chunk_len),
            held: BUFFERS_PER_READ + u32::from(shape.read_ahead),
            waits: [(); 2].map(|()| VecDeque::with_capacity(waiters)),
            costs: vec![Cost::default(); waiters].into_boxed_slice(),
        }
    }

    fn waiters(shape: &ReadShape, slots: u32) -> usize {
        match shape.get_bytes {
            Some(_) => slots as usize,
            None => 0,
        }
    }

    fn charge(shape: &ReadShape, slots: u32) -> Option<usize> {
        let each = 2 * size_of::<Waiter>() + size_of::<Cost>();
        Self::waiters(shape, slots).checked_mul(each)
    }

    fn cost(&self, bytes: u64) -> Cost {
        let commands = bytes.div_ceil(self.span.max(1)).max(1);
        Cost {
            bytes,
            buffers: u32::try_from(commands).map_or(self.held, |commands| commands.min(self.held)),
        }
    }

    /// While the drive reads no record's bytes, `fits` enforces only the read-count and response-buffer limits.
    fn fits(&self, cost: Cost) -> bool {
        let (reads, bytes, buffers) = self.out;
        reads < self.most.0
            && buffers.saturating_add(cost.buffers) <= self.most.2
            && (bytes == 0 || bytes.saturating_add(cost.bytes) <= self.most.1)
    }

    fn asks(&self, bytes: u64, waited: bool) -> (Cost, bool) {
        let cost = self.cost(bytes);
        let behind = !waited && !self.waits[usize::from(bytes <= SMALL_BYTES)].is_empty();
        (cost, self.fits(cost) && !behind)
    }

    /// Queues request `id`, whose read of `bytes` record bytes found no seat, in its list and returns `true`, or returns `false` where the list is full; `version` is the version a woken follower joined, and `None` for a GET that never parked.
    fn wait(&mut self, id: RequestId, bytes: u64, version: Option<AllocationId>) -> bool {
        let waits = &mut self.waits[usize::from(bytes <= SMALL_BYTES)];
        let room = waits.len() < waits.capacity();
        if room {
            waits.push_back((id, bytes, version));
        }
        room
    }

    fn forget(&mut self, id: RequestId) {
        for waits in &mut self.waits {
            if !waits.is_empty() {
                waits.retain(|(waiter, ..)| *waiter != id);
            }
        }
    }

    /// Whether request `id` waits for a seat, by a scan of both lists. A live GET stands in the lists at most once and holds no read while it does, so the scan reads at most as many entries, of 48 bytes each, as the owner holds live GETs without a read, which its read-backed GET count bounds. The lists of an owner that does not count its GETs by bytes hold none.
    fn waits(&self, id: RequestId) -> bool {
        (self.waits.iter()).any(|waits| waits.iter().any(|(waiter, ..)| *waiter == id))
    }

    fn waiting(&self) -> usize {
        self.waits[0].len() + self.waits[1].len()
    }

    /// An owner whose GETs are counted by bytes keeps the cost of the read at each request slot.
    fn take(&mut self, slot: u16, cost: Cost) {
        if let Some(kept) = self.costs.get_mut(usize::from(slot)) {
            *kept = cost;
            self.out.0 += 1;
            self.out.1 += cost.bytes;
            self.out.2 += cost.buffers;
        }
    }

    /// `delivered` takes the bytes of the read at `slot` off `out` once. The caller first proves with [`Volume::read_drained`] that the drive holds no command of that read, because a failed or cancelled read delivers its `Done` while the drive can still hold one. The read keeps its place and its buffers until [`give`](Self::give).
    fn delivered(&mut self, slot: u16) {
        if let Some(cost) = self.costs.get_mut(usize::from(slot)) {
            self.out.1 -= std::mem::take(&mut cost.bytes);
        }
    }

    fn give(&mut self, slot: u16) {
        self.delivered(slot);
        if let Some(cost) = self.costs.get(usize::from(slot)) {
            self.out.0 -= 1;
            self.out.2 -= cost.buffers;
        }
    }
}

/// The owner endpoint over transport `T`, serving the storage `'s` through response buffers of arena `'a`, receiving into the pool `'m`.
pub struct Owner<'s, 'a, 'm, P: Platform, D: Disk, T> {
    config: OwnerConfig,
    crc: crate::storage::Crc32c,
    cache: Cache<'s, P>,
    registration: Registration<'s, P>,
    volume: Volume<'s, 'a, P, D>,
    /// The one request namespace every operation's requests and wire slots live in.
    requests: Requests<ValidatedChunk<'a>, Put<'s, 'a, P>>,
    serve: ServeCore,
    put: PutCore<'m>,
    checks: BodyCheckers<'a, Place>,
    /// The bytes `check_bodies_on` has charged to its budget for checking threads after the first.
    checks_beyond: usize,
    /// Bytes that `check_bodies_on` charged for the rings of the hits' chunks and for the row that holds a hit's later results.
    hit_queues: usize,
    hits_apart: bool,
    hits_told: Vec<std::sync::Arc<super::hit_walk::Hashed>>,
    ring: KeyRing,
    /// The peers the configuration granted PUT, fixed for the owner's life.
    permits: PutPermits,
    sessions: Sessions,
    ownership_view: super::owner_view::OwnerView,
    /// Each peer's pending ownership reply header and optional tenure binding.
    ownership: Box<[Option<OwnershipReply>]>,
    /// One bit per peer, set exactly when the peer's `ownership` entry holds a reply, so `send_next_ownership` scans 64 peers per word; bits past the last peer stay clear, so a search yields only peer indexes.
    ownership_queued: Box<[u64]>,
    /// How many entries of `ownership` hold a reply; `send_ownership` searches only while it is nonzero. `queue_ownership` and `take_ownership` keep this count and `ownership_queued` in step with `ownership`.
    ownership_waiting: u32,
    ownership_cursor: u16,
    ownership_leads: bool,
    /// `foreign` tracks one pending answer per peer for frames from another wire version.
    foreign: Box<[(Option<Foreign>, u64)]>,
    foreign_waiting: u32,
    /// `send_batch` sets `data_waits` when a control reply takes a send and the transport accepts zero frames of the data round's offer. The next turn's data round then leads with the whole batch.
    data_waits: bool,
    /// Replies sent before receive processing count against the turn's remaining data-send budget.
    answered: usize,
    transport: T,
    receive: &'m PacketPool<'a>,
    scratch: Box<[Option<PacketLease<'m>>]>,
    meta: Box<[Received]>,
    /// `deferred` counts the datagrams in the first slots of `scratch`, in arrival order: the `set_aside` fragments, which this turn takes behind its storage tick, and then those [`look`](Self::look) leaves for the next receive step. The remaining slots are empty between receives.
    deferred: usize,
    /// The receive step sets aside each fragment of a body longer than [`SHORT_BODY`] whose batch holds a GET, because the storage tick sends that GET's read. The count is zero between turns.
    set_aside: usize,
    offered: [Option<RequestId>; DATA_GROUP],
    unoffered: [Option<RequestId>; HAND_OVER],
    unoffered_len: usize,
    /// Set where `handing` holds a copied fragment, whose write waits for its check, or one of a short body.
    hands_now: bool,
    run: Option<Run>,
    /// `handing` holds placed fragments pending [`hand_over`](Self::hand_over).
    handing: [Option<(Place, NicHold<'a>, PeerId)>; HAND_OVER],
    handed: usize,
    /// The keys of the receive window being handled; its length is [`window_width`]'s capacity, zero when `min(batch, BatchMax)` is below two or `lookup_work` is below `AHEAD`.
    window: Box<[Key]>,
    /// The tag the window computed for each of its frames under its peer's key, at the frame's window position.
    tags: Box<[[u8; TAG_LEN]]>,
    /// The lookahead over the current window's keys; empty between windows.
    preparation: Preparation<'s, P>,
    #[cfg(test)]
    windows: Windows,
    /// The bytes start charged for `window` and the lookahead.
    #[cfg(test)]
    window_charge: usize,
    /// Encoded headers for one send round; its length bounds the round, and the round's `Outgoing` entries borrow them.
    headers: Box<[[u8; HEADER_LEN]]>,
    /// Each peer's newest bootstrap reply waiting to be sent; a newer one replaces it, as a newer HELLO replaces the handshake an older CHALLENGE named.
    replies: Box<[Option<Bootstrap>]>,
    /// How many entries of `replies` hold a waiting reply; a reply round stops once it has visited this many.
    waiting: u32,
    /// The peer the next reply round starts at.
    reply_cursor: u16,
    /// Peers whose session a send batch found exhausted; the batch's end retires their requests, as a replaced session's activation does.
    exhausted: Vec<PeerId>,
    /// Each request slot's bound read.
    bound: Box<[Option<Bound>]>,
    seats: Seats,
    /// The GETs parked behind fills in progress, by request slot.
    parked: Parked<'s, P>,
    /// Each read operation slot's request slot.
    by_op: Box<[Option<u16>]>,
    walks: Walks,
    events: Vec<ReadEvent<'a>>,
    /// The peers served, numbered from 0.
    peers: u16,
    admission: Admission,
    exit: Option<crate::failover::report::ExitTracker>,
    handoff: Option<Handoff>,
    /// Last state and token observed before receives and after storage work.
    authority_seen: (
        crate::failover::serving::State,
        Option<crate::failover::serving::Token>,
    ),
    close_effects: CloseEffects,
    /// The volume's last quiesce progress, once the owner closed.
    quiesce: Option<crate::storage::QuiesceProgress>,
    /// The turn time at which the maintenance stage's rest ends, while it rests.
    maintain_rest_until_us: Option<u64>,
    /// Set when the turn publishes an ended fill.
    turn_ended: bool,
    /// Set when the turn's receive step takes a PUT BEGIN.
    turn_begun: bool,
    /// `turn_fragment` records whether any look in the turn claimed a fragment from a body with more than [`SHORT_FRAGMENTS`] fragments.
    turn_fragment: bool,
    /// Consecutive turns that left the checking threads' verdicts.
    verdicts_passed: u32,
    /// The verdicts out that the write of a copied fragment waits for.
    copied_out: u32,
    /// Consecutive turns that deferred the maintenance stage.
    maintain_passed: u32,
    /// The turn time of the last turn that reached the maintenance stage.
    maintained_us: u64,
    /// The PUT PREPAREs taken since then.
    maintain_prepares: u32,
    /// Whether the last maintenance call left a volume with no room above its marks and no need under their line, with nothing else to work for, and no event has asked for a call since ([`Owner::full_passes`]).
    maintain_full: bool,
    /// The turn time of the last watermark read of a rest that waits for a watermark.
    maintain_looked_us: u64,
    /// Consecutive turns of that rest that passed the watermark read.
    maintain_look_passed: u32,
    /// `timed_at_us` lets `poll` check one deadline for both egress control and volume service.
    timed_at_us: u64,
    service_at_us: u64,
    service_waits: bool,
    /// Whether the last maintenance call left work, read the volume short of its watermarks, or was refused.
    maintain_owed: bool,
    /// The latest domain report sets the fill budget for maintenance deferral. Each PUT PREPARE and publication consumes one budgeted fill, down to zero.
    maintain_room: u64,
    /// Whether the last maintenance call that read the domain left the volume in need ([`OwnerConfig::need`]). It is set until the first such call.
    maintain_pressed: bool,
    /// The storage's maintenance minimum, which is its configuration's and stands for the tenure.
    maintain_least: usize,
    /// The units of the largest record. A fragment leaves the maintenance call for later only while the free units stand no further under their mark than that: by what the last call read, and what uploads took since.
    largest_units: u64,
    /// The units under the low mark at the last domain report, with the units of evictions in flight counted as free.
    units_short: u64,
    /// Steps the last maintenance call was funded with, and the calls funded with more than the storage's minimum.
    #[cfg(test)]
    maintain_funded: (usize, u64),
    /// Steps the last turn's maintenance call spent, and whether its allowance stopped it.
    #[cfg(test)]
    maintain_spent: (usize, bool),
    /// Receive batches and storage ticks the last turn ran.
    #[cfg(test)]
    turn_stages: (u32, u32),
    /// Whether the last turn's PUT core admitted a placement as a run waiter under the cap. A claim that waits for the journal alone registers as one too, so it brings a maintenance call in that turn; it has no mark of its own and brings none in the turns behind it.
    run_wait_woke: bool,
    /// `pass_visits` counts read visits over the owner's lifetime: `.0` for the ended pass and `.1` for the grant pass.
    #[cfg(test)]
    pass_visits: (u64, u64),
    #[cfg(test)]
    release_asks: u64,
    /// `reply_rounds` counts calls to `send_replies` over the owner's lifetime.
    #[cfg(test)]
    reply_rounds: u64,
    /// `staged_digests` marks the DATA frames the send batches pulled, one bit for each fragment index below 64: `.0` for a frame that carried a body digest and `.1` for a frame that carried none.
    #[cfg(test)]
    staged_digests: (u64, u64),
    /// The read-response pool's count of last-reference returns at the last reap.
    reaped_at: u64,
    regrant: bool,
    wanting: Box<[u64]>,
    kept_reads: Box<[u64]>,
    /// Set for the length of a turn, so a turn that unwound leaves it set.
    armed: bool,
    /// Whether the last turn ended behind a recovery of its transport's device ([`Datagrams::recovered`]), ahead of its stages. Each turn writes it once, behind its reclaim: set where that turn ends so, clear in every other turn. A turn ends so only where it reads the flag clear, so no two turns in a row do.
    ended_behind_recovery: bool,
    /// Whether a control step ended without the answer of its ask for the transport's exceeded count, which that ask still owes.
    exceeded_late: bool,
    /// A turn unwound: while the owner is open or its volume lost, later GETs and PUT BEGINs are refused `OwnerUnavailable`; every read keeps its custody, and the flag stays set after a close.
    poisoned: bool,
    /// The request whose follower the wake pass took out of the parked table for its acquisition, from the take until the acquisition returns. A turn that unwound inside the acquisition leaves it set: the follower dropped with the unwind, so that request is neither parked nor bound to a read, and the next [`wake`](Self::wake) counts it among the requests a wake ended and, unless it ended in between, ends it as it ends a parked request under the read admission an unwound turn leaves. A read that the acquisition had admitted ahead of the unwind, where the unwind came in that read's first device submit, stays in the volume's custody: the owner bound it to no request, so the request's release waits for no read.
    waking: Option<RequestId>,
    /// The owner's own receive returned its transport closed ([`DatagramError::Closed`]). That arm of the receive is the flag's one write, and the flag stays set for the rest of the attach; a receive that reports a failure sets none.
    transport_closed: bool,
    /// The tenure's coverage fencing governs FILL admission and INVALIDATE writes. Invalidation returns `InvalidateError::Withdrawn` when `coverage` is `None`.
    coverage: Option<Fencing>,
    warm_read: Option<crate::storage::store::Read<crate::failover::records::ShardRecord>>,
    /// Set once [`Owner::publish_fill`] returned a lease. Together with `PutReport::published`, this flag requires the coverage install to precede the owner's first published wire PUT or local fill.
    published_locally: bool,
    store_calls: Option<(u64, Option<crate::storage::store::CallTimes>)>,
    /// What the duties' latest view changed of their word on the enrolled standby, until the turn takes it for its line.
    standby_word: Option<StandbyWord>,
    /// `held` stores at most [`INVALIDATIONS`] INVALIDATE pairs.
    held: HeldPairs,
    /// [`Owner::refuse_mutations`] sets this latch for the rest of the tenure. Each INVALIDATE then refuses `History`
    /// before any removal or coverage hold.
    mutations_refused: bool,
    /// Poll-gap observations use the last turn's start time, the source counters at that start, and the last
    /// ended turn's activity.
    last_poll_us: Option<u64>,
    turn_start: TurnSources,
    last_turn: TurnSources,
    report: OwnerReport,
}

#[cfg(test)]
mod authority_tests {
    use super::*;
    use crate::failover::serving::{Cause, Event, State};
    use crate::net::link::{Faults, network};
    use crate::net::owner_tests::{pool, start};
    use crate::storage::owner_fixture::{arena, storage};

    #[test]
    fn a_deposing_status_delivered_inside_a_poll_withdraws_and_drops_the_buffered_reply() {
        use crate::net::fetch::Releases;
        use crate::net::owner_tests::{client, hold_next_read, key, open, payload};
        use crate::storage::DeviceStatus;
        use crate::storage::device::sim::Fault;
        let object = payload(40_000, 71);
        let storage = storage(8);
        let buffers = arena(8);
        let receive = pool();
        let client_pool = pool();
        let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
        let (client_end, owner_end, net) = network(64, 8400, 71, [Faults::default(); 2]);
        let (mut owner, control) = start(
            &storage,
            &buffers,
            &receive,
            &[(key(1), 0, &object)],
            vec![owner_end],
        );
        let mut client = client(0, &client_pool, &releases, client_end);
        let turn = open(
            &mut client,
            &mut owner,
            &control,
            &[std::rc::Rc::clone(&net)],
            0,
        );
        client
            .get(key(1), 0, 1 << 20, turn * 100, 30_000_000)
            .unwrap();
        let (held, turn) = hold_next_read(&mut client, &mut owner, &control, &net, turn);
        assert!(owner.session_epoch(PeerId(0)).is_some());
        control.fault(held, Fault::Status(DeviceStatus::Nvme(0x83 << 1)));
        control.release(held);
        control.tick(64);
        let reply = Bootstrap {
            tenure: None,
            peer: PeerId(0),
            kind: Kind::Challenge,
            owner_nonce: [1; 16],
            client_nonce: [2; 16],
            epoch: 1,
            caps: owner.config.caps,
            sequence: 1,
        };
        assert!(owner.reply(reply));
        assert_eq!(owner.waiting, 1);
        let sent = owner.report.sent;
        owner.poll(turn * 100 + 100);
        let report = owner.authority_report();
        assert_eq!(
            (report.state, report.withdrawal),
            (
                State::Withdrawn,
                Some(Cause::Status(crate::failover::serving::Deposing::Conflict))
            )
        );
        assert_eq!(owner.waiting, 0, "the buffered reply is dropped");
        assert!(owner.replies.iter().all(Option::is_none));
        assert_eq!(owner.session_epoch(PeerId(0)), None, "the session ended");
        assert_eq!(
            owner.report.sent, sent,
            "PR-TEN-4: the observing poll sends nothing"
        );
    }

    #[test]
    fn an_owner_whose_turn_unwound_runs_no_reclaim_step() {
        use crate::failover::evidence::{Pair, Registrant};
        use crate::failover::poll::Verdict;
        use crate::failover::poll_tests::{owner as holder, report_of, volume};
        use crate::failover::reconcile::StandbyGate;
        use crate::failover::records::{
            AttachmentEvent, ERA, EventKind, Host, RecordedPair, VolumeState, attachment_key,
        };
        let storage = storage(8);
        let buffers = arena(8);
        let receive = pool();
        let (_client, end, _net) = network(64, 8400, 13, [Faults::default(); 2]);
        let (mut owner, _control) = start(&storage, &buffers, &receive, &[], vec![end]);
        let token = owner.volume.serving_token().expect("a serving owner");
        let own = Pair {
            exhid: token.exhid,
            key: token.key,
        };
        let holder = holder();
        let ended = Pair {
            exhid: crate::failover::identity::Exhid::new([0x31; 16]).unwrap(),
            key: attachment_key(1).unwrap(),
        };
        let replaced = Host::new(holder.host.get() + 101).unwrap();
        let mut record = volume(VolumeState::Active, holder.host);
        record.events.push(AttachmentEvent {
            seq: 1,
            kind: EventKind::Ended,
            host: replaced,
            era: ERA,
            instance: None,
        });
        record.next = 2;
        record.pairs = vec![
            RecordedPair {
                host: holder.host,
                pair: own,
                attach: 0,
                limits: None,
            },
            RecordedPair {
                host: replaced,
                pair: ended,
                attach: 1,
                limits: None,
            },
        ];
        let entries = [Registrant {
            cntlid: 1,
            holder: true,
            pair: own,
        }];
        let report = crate::failover::evidence::Report {
            submitted_at: u64::MAX,
            ..report_of(&entries)
        };
        let gate = StandbyGate::qualified();
        let verdict = Verdict::Continue;
        assert_eq!(
            owner.owner_reclaim(&gate, &holder, &verdict, Ok(&report), &record),
            [ended],
            "the serving owner returns the pair whose key the Report omits"
        );
        owner.armed = true;
        assert_eq!(
            owner.owner_reclaim(&gate, &holder, &verdict, Ok(&report), &record),
            [],
            "a turn that unwound"
        );
        owner.armed = false;
        assert!(owner.poisoned());
        assert_eq!(
            owner.owner_reclaim(&gate, &holder, &verdict, Ok(&report), &record),
            [],
            "the owner stays poisoned"
        );
    }

    #[test]
    fn a_reply_queued_before_expiry_or_withdrawal_sends_nothing() {
        for withdrawn in [false, true] {
            let storage = storage(8);
            let buffers = arena(8);
            let receive = pool();
            let (_client, end, _net) = network(64, 8400, 13, [Faults::default(); 2]);
            let (mut owner, _control) = start(&storage, &buffers, &receive, &[], vec![end]);
            let reply = Bootstrap {
                tenure: None,
                peer: PeerId(0),
                kind: Kind::Challenge,
                owner_nonce: [1; 16],
                client_nonce: [2; 16],
                epoch: 1,
                caps: owner.config.caps,
                sequence: 1,
            };
            assert!(owner.reply(reply));
            assert!(matches!(owner.send_replies(0), ReplyRound::Left(..)));
            assert_eq!(owner.report.sent, 1);
            assert!(owner.reply(reply));
            assert_eq!(owner.waiting, 1);
            owner.volume.authority_event(if withdrawn {
                Event::Withdraw(Cause::Planned)
            } else {
                Event::Expire { now: 0 }
            });
            assert_eq!(
                owner.authority_report().state,
                if withdrawn {
                    State::Withdrawn
                } else {
                    State::Serving
                }
            );
            assert_eq!(owner.send_replies(0), ReplyRound::Refused);
            assert_eq!(
                owner.report.sent, 1,
                "ResponseInIncarnation: the queued reply stays unsent"
            );
        }
    }

    #[test]
    fn active_get_and_put_send_and_write_nothing_after_authority_loss() {
        use crate::net::geometry::FRAGMENT_LEN;
        use crate::net::owner_tests::payload;
        use crate::net::put_tests::{ready_upload, request, scene, send_all};
        for change in 0..5 {
            scene(&crate::net::owner_tests::PRINCIPALS, |mut scene| {
                let object = payload(6 * FRAGMENT_LEN as usize, 31);
                let (at, serial) = ready_upload(&mut scene, &object);
                let accepted = send_all(&mut scene, at, serial, &object, 0..4);
                for &token in &accepted {
                    scene.control.hold(token);
                }
                let held = accepted.len();
                // Changes 0 and 4 expire the serving window, at the volume and through the owner.
                let expired = change == 0 || change == 4;
                let get = scene.get(0, request(1, 1), 1);
                scene.inject(0, &get);
                scene.polls(2);
                assert!(scene.owner.census().live() >= 2);
                assert!(
                    (0..2).all(|peer| scene.owner.session_epoch(PeerId(peer)).is_some()),
                    "both sessions are active before the change"
                );
                let admitted = scene.owner.volume.serving_token();
                let sent = scene.owner.report.sent;
                let writes = scene.owner.volume.report().writes_submitted;
                match change {
                    0 => {
                        scene.owner.volume.authority_event(Event::Expire { now: 0 });
                    }
                    1 => {
                        scene
                            .owner
                            .volume
                            .authority_event(Event::Withdraw(Cause::Planned));
                    }
                    2 => {
                        scene.owner.volume.serve_later_tenure();
                        assert_ne!(scene.owner.volume.serving_token(), admitted);
                    }
                    4 => {
                        let now_us = scene.turn * 100;
                        scene
                            .owner
                            .authority_event(Event::Expire { now: 0 }, now_us);
                    }
                    _ => {}
                }
                if expired || change == 3 {
                    assert_eq!(
                        scene.owner.authority_report().state,
                        State::Serving,
                        "change {change}: the tenure stays Serving"
                    );
                }
                for index in 4..6 {
                    let (header, body) = scene.fragment(at, serial, &object, index);
                    scene.inject_edited(1, &header, &body, |_| {});
                }
                assert!(
                    held > 0 && scene.control.pending() >= held,
                    "change {change}: the device holds the upload's accepted writes"
                );
                scene.turns(4);
                assert!(
                    scene.control.pending() >= held,
                    "change {change}: the held writes stay on the device until they are let go"
                );
                if expired {
                    assert_eq!(
                        (
                            scene.owner.report.sent,
                            scene.owner.volume.report().writes_submitted
                        ),
                        (sent, writes),
                        "change {change}: nothing is sent or written while the writes are held"
                    );
                }
                if change == 1 || change == 2 {
                    assert!(
                        scene.live() > 0,
                        "change {change}: the retired PUT keeps its held writes until their terminals"
                    );
                }
                if change == 1 {
                    assert!(
                        (0..2).all(|peer| scene.owner.session_epoch(PeerId(peer)).is_none()),
                        "the withdrawal ends every session"
                    );
                }
                for &token in &accepted {
                    scene.control.release(token);
                }
                scene.turns(16);
                if change == 3 {
                    assert!(
                        scene.owner.volume.report().writes_submitted > writes,
                        "without an authority change the staged segments are written"
                    );
                    assert!(
                        scene.owner.report.sent > sent,
                        "without an authority change the owner sends"
                    );
                    assert!(scene.visible(5), "and the upload publishes");
                    assert_eq!(
                        scene.control.pending(),
                        0,
                        "the device finishes every command"
                    );
                    return;
                }
                if change == 1 || change == 2 {
                    assert_eq!(
                        scene.live(),
                        0,
                        "change {change}: the held writes' terminals end the retired PUT"
                    );
                }
                assert_eq!(
                    scene.owner.report.sent, sent,
                    "ResponseInIncarnation: change {change}"
                );
                assert_eq!(
                    scene.owner.volume.report().writes_submitted,
                    writes,
                    "NoStaleEpochWriteLands: change {change}"
                );
                assert!(!scene.visible(5), "change {change}");
                if expired {
                    assert_eq!(
                        scene.control.pending(),
                        0,
                        "change {change}: the device finishes the commands it held at the expiry"
                    );
                }
            });
        }
    }

    #[test]
    fn an_authority_change_ends_a_run_wait_and_lowers_the_waiter_count() {
        use crate::net::put_tests::{
            escrow, fragmentable_storage, one_extent, pin_holes, request, run_wait_scene,
            three_extents,
        };
        let events = [Event::Close, Event::Withdraw(Cause::Planned)];
        for (event, sequence) in events
            .into_iter()
            .flat_map(|event| [(event, true), (event, false)])
        {
            run_wait_scene(
                fragmentable_storage(),
                crate::net::owner_tests::OWNER,
                |mut scene| {
                    let pins = pin_holes(scene.storage, 8);
                    let at = request(1, 1);
                    let serial = scene.begin(1, at, 10);
                    let header = if sequence {
                        scene.frame(1, Kind::PutPrepare, at, 10, three_extents(serial))
                    } else {
                        scene.frame(1, Kind::PutPrepare, at, 10, one_extent(serial, 50))
                    };
                    scene.inject(1, &header);
                    scene.polls(1);
                    assert_eq!(
                        scene.owner.put_report().run_waiters,
                        1,
                        "{event:?}, sequence {sequence}"
                    );
                    let before = scene.owner.put_report();
                    scene.owner.volume.authority_event(event);
                    scene.polls(1);
                    let report = scene.owner.put_report();
                    assert_eq!(
                        scene.owner.census().live(),
                        0,
                        "{event:?}, sequence {sequence}"
                    );
                    assert_eq!(
                        (
                            report.run_waiters,
                            report.reserve_refused,
                            report.run_wait_refused,
                            report.failed_other,
                            report.failed_timed_out,
                            report.cancelled
                        ),
                        (
                            0,
                            before.reserve_refused,
                            before.run_wait_refused,
                            before.failed_other,
                            before.failed_timed_out,
                            before.cancelled
                        ),
                        "{event:?}, sequence {sequence}: the change ends the wait without a tally: {report:?}"
                    );
                    assert_eq!(escrow(&scene), 0);
                    drop(pins);
                },
            );
        }
    }

    /// A deposition takes effect when the owner observes it: an observation before the send discards the buffered reply; an observation after the send leaves the completed send. The observations are a shard record or page fence of a later tenure, a store regression, the deposing command statuses `0x83` and `0x1B`, and a recorded successor holding the reservation; none requests a flip.
    #[test]
    fn a_deposition_between_reply_and_send_drops_the_buffered_reply() {
        use crate::failover::serving::Deposing;
        for late in [false, true] {
            for cause in [
                Cause::Flipped,
                Cause::NewerFence { page: 0, fence: 9 },
                Cause::LaterTenure,
                Cause::Regression,
                Cause::Status(Deposing::Conflict),
                Cause::Status(Deposing::PreemptAborted),
                Cause::RecordedHolder,
            ] {
                let storage = storage(8);
                let buffers = arena(8);
                let receive = pool();
                let (_client, end, _net) = network(64, 8400, 13, [Faults::default(); 2]);
                let (mut owner, _control) = start(&storage, &buffers, &receive, &[], vec![end]);
                let reply = Bootstrap {
                    tenure: None,
                    peer: PeerId(0),
                    kind: Kind::Challenge,
                    owner_nonce: [1; 16],
                    client_nonce: [2; 16],
                    epoch: 1,
                    caps: owner.config.caps,
                    sequence: 1,
                };
                assert!(owner.reply(reply));
                assert!(matches!(owner.send_replies(0), ReplyRound::Left(..)));
                assert_eq!(owner.report.sent, 1);
                assert!(owner.reply(reply));
                assert_eq!(owner.waiting, 1);
                if late {
                    assert!(matches!(owner.send_replies(0), ReplyRound::Left(..)));
                }
                owner.authority_event(Event::Withdraw(cause), 0);
                let report = owner.authority_report();
                assert_eq!(
                    (report.state, report.withdrawal, report.flip),
                    (State::Withdrawn, Some(cause), None),
                    "a same-generation deposition requests no flip"
                );
                assert_eq!(owner.waiting, 0, "{cause:?}");
                assert!(owner.replies.iter().all(Option::is_none), "{cause:?}");
                assert_eq!(owner.send_replies(0), ReplyRound::Refused);
                assert_eq!(
                    owner.report.sent,
                    if late { 2 } else { 1 },
                    "PR-TEN-4: {cause:?}, observed after the send: {late}"
                );
            }
        }
    }

    /// What a read command held across a deposition leaves: the live requests and whether the pool lends response
    /// buffers while the command is held, the custody check's count and held tokens at that point beside the held
    /// command's token, frames sent between the observation and the end, the live requests and whether every buffer
    /// returned after the terminal, and the withdrawal with its flip request.
    struct LateTerminal {
        held: (u32, bool),
        custody: (usize, Vec<crate::storage::CommandToken>),
        token: crate::storage::CommandToken,
        sent: u64,
        after: (u32, bool),
        withdrawal: (Option<Cause>, bool),
    }

    fn late_read_terminal() -> LateTerminal {
        use crate::net::fetch::Releases;
        use crate::net::owner_tests::{client, hold_next_read, key, open, payload};
        use crate::storage::PoolKind;
        let object = payload(40_000, 71);
        let storage = storage(8);
        let buffers = arena(8);
        let receive = pool();
        let client_pool = pool();
        let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
        let (client_end, owner_end, net) = network(64, 8400, 71, [Faults::default(); 2]);
        let (mut owner, control) = start(
            &storage,
            &buffers,
            &receive,
            &[(key(1), 0, &object)],
            vec![owner_end],
        );
        let idle = buffers.report(PoolKind::ReadResponse).free;
        let mut client = client(0, &client_pool, &releases, client_end);
        let turn = open(
            &mut client,
            &mut owner,
            &control,
            &[std::rc::Rc::clone(&net)],
            0,
        );
        client
            .get(key(1), 0, 1 << 20, turn * 100, 30_000_000)
            .unwrap();
        let (held, turn) = hold_next_read(&mut client, &mut owner, &control, &net, turn);
        owner.authority_event(Event::Withdraw(Cause::Flipped), turn * 100);
        assert_eq!(owner.session_epoch(PeerId(0)), None, "the session ended");
        let sent = owner.report.sent;
        for at in 1..4 {
            owner.poll(turn * 100 + at);
        }
        let lent = buffers.report(PoolKind::ReadResponse).free < idle;
        let held_state = (owner.census().live(), lent);
        let custody = crate::storage::device::custody_witness::judged(&control, &buffers);
        control.release(held);
        control.tick(64);
        for at in 4..12 {
            owner.poll(turn * 100 + at);
            control.tick(64);
        }
        let report = owner.authority_report();
        LateTerminal {
            held: held_state,
            custody,
            token: held,
            sent: owner.report.sent - sent,
            after: (
                owner.census().live(),
                buffers.report(PoolKind::ReadResponse).free == idle,
            ),
            withdrawal: (report.withdrawal, report.flip.is_some()),
        }
    }

    /// A read command of a deposed tenure reaches its terminal after the owner observed the successor. Until that
    /// terminal the request stays live while the command holds its response buffers, so no later request is given
    /// them; the terminal's bytes are never sent, and after it the request ends and the buffers return to the pool.
    /// The withdrawal requests no flip.
    #[test]
    fn a_late_read_terminal_after_a_deposition_sends_nothing_and_keeps_its_buffers_until_then() {
        let run = late_read_terminal();
        assert_eq!(
            run.held,
            (1, true),
            "the request stays live while the held command keeps its response buffers"
        );
        assert_eq!(
            run.custody,
            (1, vec![run.token]),
            "the held command's buffer stays in storage custody"
        );
        assert_eq!(run.sent, 0, "PR-TEN-4: the late terminal sends nothing");
        assert_eq!(
            run.after,
            (0, true),
            "the terminal releases the request and every response buffer"
        );
        assert_eq!(run.withdrawal, (Some(Cause::Flipped), false));
    }

    /// The `RELEASE_UNDRAINED` plant releases a request at the withdrawal while its device command still holds its
    /// response buffers, so the live-request half of the late-terminal test's `held` assertion reads 0 where that test
    /// requires 1. The pool keeps lending the held command's buffers in both runs; the plant leaves buffer custody as
    /// it is, so the custody check judges the held command's buffer in storage custody here too.
    #[test]
    fn negative_control_a_request_released_at_withdrawal_leaves_its_buffers_with_the_device() {
        RELEASE_UNDRAINED.set(true);
        let run = late_read_terminal();
        RELEASE_UNDRAINED.set(false);
        assert_eq!(
            run.held,
            (0, true),
            "a request released while a device command holds its response buffers"
        );
        assert_eq!(
            run.custody,
            (1, vec![run.token]),
            "the plant leaves the held command's buffer in storage custody"
        );
    }

    /// A withdrawal followed by a `Close` before the owner observes either still ends the sessions and withholds fills at the next turn, and that turn returns while the test holds the pool gate.
    #[test]
    fn close_effects_run_at_the_first_observed_withdrawal_without_waiting_on_the_pool_gate() {
        use crate::net::fetch::Releases;
        use crate::net::owner_tests::{client, open};
        use crate::storage::Readiness;
        let storage = storage(8);
        let buffers = arena(8);
        let receive = pool();
        let client_pool = pool();
        let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
        let (client_end, owner_end, net) = network(64, 8400, 17, [Faults::default(); 2]);
        let (mut owner, control) = start(&storage, &buffers, &receive, &[], vec![owner_end]);
        let mut client = client(0, &client_pool, &releases, client_end);
        let turn = open(&mut client, &mut owner, &control, &[net], 0);
        assert!(owner.session_epoch(PeerId(0)).is_some());
        assert_eq!(owner.readiness(), Readiness::Live);
        owner
            .volume
            .authority_event(Event::Withdraw(Cause::Planned));
        owner.volume.authority_event(Event::Close);
        assert_eq!(owner.authority_report().state, State::Closed);
        assert_eq!(owner.close_effects, CloseEffects::Awaiting);
        storage.with_pool_gate_held(|| owner.poll(turn * 100));
        assert_eq!(owner.session_epoch(PeerId(0)), None, "the session ended");
        assert_eq!(owner.readiness(), Readiness::Withheld);
        assert_eq!(owner.close_effects, CloseEffects::GateOwed);
        owner.poll(turn * 100 + 100);
        assert_eq!(owner.close_effects, CloseEffects::Applied);
    }

    #[test]
    fn sender_round_rechecks_the_window_after_batch_preparation() {
        use crate::net::owner_tests::Whole;
        use std::{cell::Cell, rc::Rc};
        struct Clock(Rc<Cell<u64>>, Rc<Cell<usize>>);
        impl crate::storage::ServingClock for Clock {
            fn now_us(&self) -> Option<u64> {
                self.1.set(self.1.get() + 1);
                Some(self.0.get())
            }
        }
        crate::net::put_tests::scene(&crate::net::owner_tests::PRINCIPALS, |mut scene| {
            let time = Rc::new(Cell::new(0));
            let readings = Rc::new(Cell::new(0));
            scene
                .owner
                .volume
                .set_serving_clock(Box::new(Clock(Rc::clone(&time), Rc::clone(&readings))));
            let epoch = scene.owner.sessions.active(PeerId(0)).unwrap().epoch;
            let token = scene.owner.volume.serving_token();
            let Owner {
                volume,
                crc,
                ring,
                sessions,
                config,
                transport,
                headers,
                exhausted,
                report,
                ..
            } = &mut scene.owner;
            let mut sender = Sender {
                volume,
                token,
                crc: *crc,
                ring,
                sessions,
                endpoint: config.endpoint,
                transport,
                headers,
                exhausted,
                report,
                denied: None,
            };
            let frame = Out {
                peer: PeerId(0),
                epoch,
                header: Header {
                    status: Status::Missing as u16,
                    ..header(Kind::Error, 1, [0; 32])
                },
                payload: [Payload::EMPTY; 2],
                body_crc: 0,
                digest: None,
                resend: 0,
            };
            let before = sender.report.sent;
            assert_eq!(
                sender.round::<SMALL_ROUND>(&mut Whole(std::iter::once(frame))),
                (1, true)
            );
            assert_eq!(
                sender.report.sent,
                before + 1,
                "the control frame reached the transport"
            );
            let taken = readings.get();
            let mut moved = Whole(std::iter::once(frame).inspect(|_| time.set(u64::MAX)));
            assert_eq!(
                sender.round::<SMALL_ROUND>(&mut moved),
                (1, true),
                "a window that ends while the round pulls its frame denies the transport call"
            );
            assert_eq!(
                (sender.report.sent, readings.get() - taken),
                (before + 1, 1),
                "the round staged on the latest deadline sample, read the window ahead of its call, and sent nothing"
            );
            assert_eq!(
                sender.round::<SMALL_ROUND>(&mut Whole(std::iter::once(frame))),
                (1, true)
            );
            assert_eq!(sender.report.sent, before + 1, "ResponseInIncarnation");
            sender.sessions.set_send(PeerId(0), u64::MAX - 1);
            let held = SMALL_ROUND.min(sender.headers.len());
            let mut batch = Whole(std::iter::repeat_n(frame, held + 1));
            assert_eq!(
                sender.round::<SMALL_ROUND>(&mut batch),
                (held, true),
                "a round denied behind the window's end counts the frames one round holds"
            );
            assert_eq!(
                batch.0.count(),
                1,
                "the frame past the round stays with the caller"
            );
            assert_eq!(sender.report.sent, before + 1, "ResponseInIncarnation");
            assert_eq!(
                sender.sessions.next_sequence(PeerId(0)),
                Ok(u64::MAX - 1),
                "a denied round takes no send sequence"
            );
        });
    }
}

/// The owner's progress through a withdrawal's close effects, which start at the first turn that observes the machine's withdrawal cause.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CloseEffects {
    /// The owner awaits its first observation of a withdrawal cause.
    Awaiting,
    /// The sessions ended; each observation retries `Storage::try_withdraw` until the pool gate passes.
    GateOwed,
    Applied,
}

/// Whether the owner admits GETs and PUTs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Admission {
    Open,
    /// A planned exit stops admission in stages while the owner serves GET hits. A successful [`Owner::resume`]
    /// restores `Open`.
    Draining(DrainStage),
    /// The volume was lost; later GETs and PUT BEGINs are refused `OwnerUnavailable`.
    Lost,
    /// The owner closed; it receives and sends nothing.
    Closed,
}

impl Admission {
    /// Ends admission for a lost volume; a closed owner stays closed.
    fn lose(&mut self) {
        if matches!(self, Self::Open | Self::Draining(_)) {
            *self = Self::Lost;
        }
    }
}

/// The stage of a planned drain, ordered `Fills` before `Mutations`. A drain starts at either stage and moves only to
/// a later one. `Fills` rejects PUT BEGIN with `Status::OwnerUnavailable` and terminates unpublished uploads.
/// `Mutations` also rejects INVALIDATE and every other membership change. The owner serves GET hits in both stages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DrainStage {
    Fills,
    Mutations,
}

/// Where the withdrawn owner's planned transfer stands, as its driver records it through
/// [`Owner::transfer_submitted`], [`Owner::transfer_committed`] and [`Owner::transfer_settled`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handoff {
    /// The transfer write to `target` is submitted, or its refused or unknown outcome awaits the record read that
    /// decides between the exit and the one same-host restart.
    Outstanding {
        target: crate::failover::records::Host,
    },
    /// The store acknowledged the transfer: the record names the standby owner.
    Committed,
}

impl<'s, 'a, 'm, P: Platform, D: Disk, T: Datagrams<'a>> Owner<'s, 'a, 'm, P, D, T> {
    /// Starts an owner over `bundle`, serving the peers `keys` names through `transport`, receiving into `receive`.
    ///
    /// Volume ticks advance bootstrap while serving authority permits metadata.
    /// Recovered reads require Serving and Live; fills also require
    /// AllocationReady. A bootstrap reply, a CHALLENGE or a READY, leaves only
    /// behind the authority's reply admission, which a Serving authority grants
    /// under its held token inside its window, so a Recovering or Unformatted
    /// volume keeps bootstrap replies withheld. An ownership reply bound to no
    /// session tenure, the HOLDER that answers a WHO HOLDS, needs the serving
    /// token and no reply admission, so an owner that holds its token while
    /// its volume recovers sends it.
    /// An unformatted volume requires an explicit [`format`](Self::format)
    /// before replay can reach Live; see [`begin_replay`](Self::begin_replay).
    ///
    /// The ring read of the `Batch` check and the nonce fill run the caller's code with `bundle` in this frame. An
    /// unwind of either leaves `start` with its own payload, behind the drop of `bundle` inside an unwind boundary:
    /// the volume holds the serving authority, whose clock runs the caller's code as it drops, so it drops while no
    /// unwind passes it. `transport` drops in the frame that unwound.
    ///
    /// # Errors
    ///
    /// `start` refuses at the first failing check, in this order: `Foreign`, `Caps`, `Requests`, `Puts`, `RunWaiters`,
    /// `FillCapacity`, `WatermarkFloor`, `GetReserve`, `CommonGets`, `Followers`, `ParkedAnswers`, `LookupWork`, `Geometry`, `Capacity`, `ReplyRing`, `Borrowed`, `Maintenance`, `NoWatermarks`, `NoMaintainer`, `Batch`, `Entropy`, `Keys`, `Permits`, then `Budget`.
    /// Each refusal returns `bundle` and `transport` with `budget` unchanged.
    /// `Keys` and `Permits` can also wrap budget failures during their own loads.
    pub fn start(
        config: OwnerConfig,
        bundle: Bundle<'s, 'a, P, D>,
        keys: Keys<'_>,
        transport: T,
        receive: &'m PacketPool<'a>,
        budget: &mut EngineBudget,
    ) -> Result<Self, Box<Refused<'s, 'a, P, D, T>>> {
        Self::start_with_nonce(config, bundle, keys, transport, receive, budget, os_entropy)
    }

    /// [`start`](Self::start) with the boot nonce filled by `nonce` where
    /// `start` reads the operating system's entropy: `nonce` runs only after
    /// the checks through `Batch` pass and before `Keys`.
    ///
    /// # Errors
    ///
    /// As [`start`](Self::start).
    pub(crate) fn start_with_nonce(
        config: OwnerConfig,
        mut bundle: Bundle<'s, 'a, P, D>,
        keys: Keys<'_>,
        transport: T,
        receive: &'m PacketPool<'a>,
        budget: &mut EngineBudget,
        mut nonce: impl FnMut(&mut [u8; 16]) -> Result<(), EntropyError>,
    ) -> Result<Self, Box<Refused<'s, 'a, P, D, T>>> {
        let refuse = |error, bundle, transport| {
            Err(Box::new(Refused {
                error,
                bundle,
                transport,
            }))
        };
        let shape = bundle.volume.read_shape();
        let storage = bundle.volume.storage();
        if !std::ptr::eq(bundle.cache.storage(), storage)
            || !std::ptr::eq(bundle.registration.storage(), storage)
        {
            return refuse(OwnerError::Foreign, bundle, transport);
        }
        if !(1..=MAX_SLOT_CAP).contains(&config.caps.slots)
            || !(1..=MAX_WINDOW).contains(&config.caps.window)
        {
            return refuse(OwnerError::Caps, bundle, transport);
        }
        let peers = u16::try_from(keys.principals.len()).unwrap_or(0);
        let (slots, share) = (config.request_slots, config.peer_requests);
        let shares = u64::from(peers) * u64::from(share);
        if peers == 0
            || slots == 0
            || slots > super::requests::MAX_REQUEST_SLOTS
            || share == 0
            || shares > u64::from(slots)
            || config.serve.slots < config.caps.slots
            || config.serve.replies == 0
            || !ServeCore::replies_fit(config.serve.replies, peers)
        {
            return refuse(OwnerError::Requests, bundle, transport);
        }
        let write_cap = u64::from(bundle.volume.write_share());
        let segment_len = bundle.volume.segment_len();
        let joins = bundle.volume.joins_writes();
        if !config.put.fits(
            (peers, slots),
            (receive.data_cap(), write_cap, segment_len, joins),
        ) {
            return refuse(OwnerError::Puts, bundle, transport);
        }
        let (puts, run_waiters) = (config.put.puts, config.put.run_waiters);
        if puts > 0 && !(1..=puts).contains(&run_waiters) {
            return refuse(
                OwnerError::RunWaiters { run_waiters, puts },
                bundle,
                transport,
            );
        }
        let capacity = storage.fill_capacity();
        if puts as usize > capacity {
            return refuse(
                OwnerError::FillCapacity { puts, capacity },
                bundle,
                transport,
            );
        }
        let records = bundle.volume.fill_records();
        let short = config
            .put
            .short_class(records, bundle.volume.fill_buffers());
        if let Some((class, buffers, needed)) = short {
            let error = OwnerError::PutBuffers {
                class,
                buffers,
                needed,
            };
            return refuse(error, bundle, transport);
        }
        if puts > 0
            && let Some(terms) = storage.floor_terms()
            && let Some(marks) = terms.marks
        {
            let small = config.put.small_puts.min(puts);
            let floor = terms.floor_classed(puts - small, small);
            if !floor.is_ok_and(|floor| marks.low_units >= floor) {
                let low_units = marks.low_units;
                return refuse(
                    OwnerError::WatermarkFloor { low_units, floor },
                    bundle,
                    transport,
                );
            }
        }
        let get_places = (share.checked_sub(config.peer_put_reserve))
            .filter(|places| *places >= config.peer_get_reserve);
        let (true, Some(get_places)) = (config.reserves_fit(), get_places) else {
            return refuse(OwnerError::GetReserve, bundle, transport);
        };
        if !config.common_fits(peers, get_places) {
            return refuse(OwnerError::CommonGets, bundle, transport);
        }
        let most = share.saturating_add(config.common_gets);
        if !config.follow.fits() {
            return refuse(OwnerError::Followers, bundle, transport);
        }
        let (replies, peer_followers) = (config.serve.replies, config.follow.peer_followers);
        if config.follow.followers > 0 && replies < peer_followers {
            return refuse(
                OwnerError::ParkedAnswers {
                    replies,
                    peer_followers,
                },
                bundle,
                transport,
            );
        }
        if config.follow.followers > 0
            && let Some(minimum) = storage.join_minimum()
            && config.lookup_work < minimum
        {
            return refuse(OwnerError::LookupWork { minimum }, bundle, transport);
        }
        if let Err(error) = FragmentGeometry::new(inputs(&shape)) {
            return refuse(OwnerError::Geometry(error), bundle, transport);
        }
        // A PUT's record starts no read, so the slots the PUT cap can never fill are the ones that each need a read's backing; `fits` held the cap to the slots. The count is held to `read_backed`, the GET records the volume's read operation records and response buffers back at once.
        let by_bytes = shape.get_bytes.is_some();
        let read_backed = gets_backed(
            shape.read_ops,
            shape.response_buffers,
            buffers_a_read(shape.read_ahead, shape.record_commands),
            by_bytes,
        );
        if slots - puts > read_backed {
            let error = OwnerError::Capacity {
                slots,
                puts,
                read_ops: shape.read_ops,
                buffers: shape.response_buffers,
            };
            return refuse(error, bundle, transport);
        }
        // Each PUT a peer holds requires one reply-ring entry and occupies one request slot that would otherwise be available to GETs.
        let places = most.min(config.caps.slots);
        let peer_puts = config.put.peer_puts.min(places);
        let gets = (places - peer_puts).min(read_backed);
        let follow = config.follow;
        let parked = if follow.followers == 0 {
            0
        } else {
            follow.peer_followers.min(follow.followers).min(gets)
        };
        let reading = if config.serve.max_wait_us > READ_ANSWER_US {
            ServeConfig::read_answers(gets - parked)
        } else {
            0
        };
        let floor = parked + reading + peer_puts;
        #[cfg(test)]
        let floor = if super::parked::planted(super::parked::Plant::RingUnchecked) {
            0
        } else {
            floor
        };
        if config.serve.replies < floor {
            let replies = config.serve.replies;
            return refuse(OwnerError::ReplyRing { replies, floor }, bundle, transport);
        }
        // A read the volume was handed over with holds a read operation record after its buffers returned, so the count of live reads is checked beside the buffers, and no read admitted ahead of the start holds a read operation record that `read_backed` counts.
        if shape.response_free != shape.response_buffers || shape.read_live != 0 {
            return refuse(OwnerError::Borrowed, bundle, transport);
        }
        if config.maintain_work != 0 && config.maintain_work < storage.maintain_minimum() {
            return refuse(
                OwnerError::Maintenance {
                    minimum: storage.maintain_minimum(),
                },
                bundle,
                transport,
            );
        }
        // Object replacement, INVALIDATE that removes an object, and FILL refusal at publication each retire a slot. With `puts > 0`, start requires maintenance watermarks and either `maintain_work != 0` or `caller_maintains` so maintenance can reclaim retired slots. The `FillCapacity` check rejects zero fill capacity when `puts > 0`, so `floor_terms` reads live storage here.
        if puts > 0 {
            let watermarked = (storage.floor_terms()).is_some_and(|terms| terms.marks.is_some());
            let maintained = config.maintain_work != 0 || config.caller_maintains;
            #[cfg(test)]
            let (watermarked, maintained) =
                if super::parked::planted(super::parked::Plant::MaintenanceUnchecked) {
                    (true, true)
                } else {
                    (watermarked, maintained)
                };
            if !watermarked {
                return refuse(OwnerError::NoWatermarks, bundle, transport);
            }
            if !maintained {
                return refuse(OwnerError::NoMaintainer, bundle, transport);
            }
        }
        // The Batch check reads the transport's ring and the nonce fill runs behind it: both are the caller's code,
        // called with the bundle in this frame, whose volume holds the serving authority. An unwind of either is
        // caught with its payload kept, the bundle drops inside an unwind boundary, and the same payload resumes.
        let filled = catch_unwind(AssertUnwindSafe(|| {
            if config.batch < 2
                || u64::from(config.batch) + u64::from(transport.rx_ring())
                    > u64::from(receive.control_reserve())
            {
                return Err(OwnerError::Batch);
            }
            let boot = nonce_from(&mut nonce).map_err(OwnerError::Entropy)?;
            let key = nonce_from(&mut nonce).map_err(OwnerError::Entropy)?;
            if key == boot {
                return Err(OwnerError::Entropy(EntropyError::Repeated));
            }
            Ok((boot, key))
        }));
        let (nonce, resend_key) = match filled {
            Ok(Ok(drawn)) => drawn,
            Ok(Err(error)) => return refuse(error, bundle, transport),
            Err(payload) => {
                let _ = contain(move || drop(bundle));
                resume_unwind(payload)
            }
        };
        let mut staged = *budget;
        let ring = match KeyRing::load(keys.principals, keys.entries, keys.epoch, &mut staged) {
            Ok(ring) => ring,
            Err(error) => return refuse(OwnerError::Keys(error), bundle, transport),
        };
        let permits = match PutPermits::load(&ring, keys.put, &mut staged) {
            Ok(permits) => permits,
            Err(error) => return refuse(OwnerError::Permits(error), bundle, transport),
        };
        let batch = config.batch as usize;
        let headers = batch.min(SEND_ROUND);
        let window = window_width(&config, storage);
        let maintain_least = storage.maintain_minimum();
        let largest_units = storage.floor_terms().map_or(0, |terms| terms.record_units);
        let fragments = FragmentGeometry::fragments(storage.payload_cap() as u64) as u32;
        let turn = Self::charges(&config, &bundle.volume, peers)
            .map_or(usize::MAX, |charges| charges.request_table);
        // Each charge lands on `staged`, a copy that replaces `budget` only once every part is built.
        let built = staged.charge(turn).and_then(|()| {
            let sessions = Sessions::new(Role::Owner, nonce, config.caps, peers, &mut staged)?;
            let requests = Requests::new(
                RequestTable::new(slots, peers, most),
                config.serve.slots,
                &mut staged,
            )?;
            let serve = ServeCore::new(
                config.serve,
                &requests,
                config.batch,
                0,
                (
                    shape.read_windows,
                    shape.read_ahead,
                    read_backed,
                    (get_places, config.common_gets),
                ),
                &mut staged,
            )?;
            let limits = PutLimits {
                linger_us: config.serve.linger_us,
                max_wait_us: config.serve.max_wait_us,
                tries: config.lookup_retries,
                work: config.lookup_work,
                fragments,
                write_cap,
                lends: config.put.lends(receive.data_cap(), shape.chunk_len),
            };
            let put = PutCore::new(config.put, &limits, resend_key, &requests, &mut staged)?;
            let checks = Checker::<NicHold<'a>, Place>::charge(
                checks_capacity(&config.put),
                usize::from(peers),
            );
            staged.charge(checks.unwrap_or(usize::MAX))?;
            Ok((sessions, requests, serve, put))
        });
        let (sessions, requests, serve, mut put) = match built {
            Ok(parts) => parts,
            Err(error) => return refuse(OwnerError::Budget(error), bundle, transport),
        };
        *budget = staged;
        let pays = config.put.commands >= 2 && config.put.command_bytes >= 2 * segment_len;
        bundle.volume.turns_pay_a_pair(pays);
        bundle.volume.count_clients(put.take_clients());
        let Bundle {
            cache,
            registration,
            volume,
        } = bundle;
        let reaped_at = volume.response_holds_ended();
        let authority_seen = (volume.authority_state(), volume.serving_token());
        let large_places = config.put.puts.saturating_sub(config.put.small_puts);
        volume.storage().set_large_places(large_places);
        let checks = BodyCheckers::start(checks_capacity(&config.put), &[], &ring)
            .expect("the inline checker starts no thread");
        Ok(Self {
            config,
            crc: crate::storage::Crc32c::detect(),
            cache,
            registration,
            volume,
            requests,
            serve,
            put,
            checks,
            checks_beyond: 0,
            hit_queues: 0,
            hits_apart: false,
            hits_told: Vec::new(),
            ring,
            permits,
            sessions,
            ownership_view: super::owner_view::OwnerView::default(),
            ownership: vec![None; usize::from(peers)].into_boxed_slice(),
            ownership_queued: vec![0; usize::from(peers).div_ceil(64)].into_boxed_slice(),
            ownership_waiting: 0,
            ownership_cursor: 0,
            ownership_leads: false,
            foreign: vec![(None, 0); usize::from(peers)].into_boxed_slice(),
            foreign_waiting: 0,
            data_waits: false,
            answered: 0,
            transport,
            receive,
            scratch: std::iter::repeat_with(|| None).take(batch).collect(),
            meta: vec![Received::default(); batch].into_boxed_slice(),
            deferred: 0,
            set_aside: 0,
            offered: [None; DATA_GROUP],
            unoffered: [None; HAND_OVER],
            unoffered_len: 0,
            hands_now: false,
            run: None,
            handing: [const { None }; HAND_OVER],
            handed: 0,
            window: vec![[0; 32]; window].into_boxed_slice(),
            tags: vec![[0; TAG_LEN]; window].into_boxed_slice(),
            preparation: Preparation::new(storage),
            #[cfg(test)]
            windows: Windows::default(),
            #[cfg(test)]
            window_charge: Self::window_bytes(window),
            headers: vec![[0; HEADER_LEN]; headers].into_boxed_slice(),
            replies: vec![None; usize::from(peers)].into_boxed_slice(),
            waiting: 0,
            reply_cursor: 0,
            exhausted: Vec::with_capacity(usize::from(peers)),
            bound: vec![None; slots as usize].into_boxed_slice(),
            seats: Seats::new(&shape, read_backed, slots),
            parked: Parked::new(config.follow, slots, peers),
            by_op: vec![None; shape.read_ops as usize].into_boxed_slice(),
            walks: Walks::new(
                crate::storage::Crc32c::detect(),
                shape.read_ops,
                ServeCore::digest_row(shape.read_windows),
            ),
            events: Vec::with_capacity(events(&shape)),
            peers,
            admission: Admission::Open,
            exit: None,
            handoff: None,
            authority_seen,
            close_effects: CloseEffects::Awaiting,
            quiesce: None,
            maintain_rest_until_us: None,
            timed_at_us: 0,
            service_at_us: 0,
            service_waits: false,
            turn_ended: false,
            turn_begun: false,
            turn_fragment: false,
            verdicts_passed: 0,
            copied_out: 0,
            maintain_passed: 0,
            maintained_us: 0,
            maintain_prepares: 0,
            maintain_full: false,
            maintain_looked_us: 0,
            maintain_look_passed: 0,
            maintain_owed: false,
            maintain_room: 0,
            maintain_pressed: true,
            maintain_least,
            largest_units,
            units_short: 0,
            #[cfg(test)]
            maintain_funded: (0, 0),
            #[cfg(test)]
            maintain_spent: (0, false),
            #[cfg(test)]
            turn_stages: (0, 0),
            run_wait_woke: false,
            #[cfg(test)]
            pass_visits: (0, 0),
            #[cfg(test)]
            release_asks: 0,
            #[cfg(test)]
            reply_rounds: 0,
            #[cfg(test)]
            staged_digests: (0, 0),
            reaped_at,
            regrant: true,
            wanting: vec![0; (slots as usize).div_ceil(64)].into_boxed_slice(),
            kept_reads: vec![0; (shape.read_ops as usize).div_ceil(64)].into_boxed_slice(),
            armed: false,
            ended_behind_recovery: false,
            exceeded_late: false,
            poisoned: false,
            waking: None,
            transport_closed: false,
            coverage: None,
            warm_read: None,
            published_locally: false,
            store_calls: None,
            standby_word: None,
            held: HeldPairs::new(peers),
            mutations_refused: false,
            last_poll_us: None,
            turn_start: TurnSources::default(),
            last_turn: TurnSources::default(),
            report: OwnerReport::default(),
        })
    }

    /// The bytes [`start`](Self::start) charges by part, or `None` when a sum overflows or the serve core's charge refuses the reply rings' geometry.
    pub fn charges(
        config: &OwnerConfig,
        volume: &Volume<'s, 'a, P, D>,
        peers: u16,
    ) -> Option<OwnerCharges> {
        Self::charges_over(config, volume.storage(), &volume.read_shape(), peers)
    }

    pub(crate) fn charges_over(
        config: &OwnerConfig,
        storage: &crate::storage::Storage<P>,
        shape: &ReadShape,
        peers: u16,
    ) -> Option<OwnerCharges> {
        let window = window_width(config, storage);
        let fragments = FragmentGeometry::fragments(storage.payload_cap() as u64) as u32;
        let (slots, batch) = (config.request_slots, config.batch as usize);
        let headers = batch.min(SEND_ROUND);
        let peer_count = usize::from(peers);
        let scratch = batch
            .checked_mul(size_of::<Option<PacketLease<'m>>>() + size_of::<Received>())?
            .checked_add(headers.checked_mul(HEADER_LEN)?)?
            .checked_add(peer_count.checked_mul(
                size_of::<Option<Bootstrap>>()
                    + size_of::<PeerId>()
                    + size_of::<Option<OwnershipReply>>()
                    + size_of::<(Option<Foreign>, u64)>(),
            )?)?
            .checked_add(peer_count.div_ceil(64).checked_mul(size_of::<u64>())?)?
            .checked_add((slots as usize).checked_mul(size_of::<Option<Bound>>())?)?
            .checked_add(
                (slots as usize)
                    .div_ceil(64)
                    .checked_mul(size_of::<u64>())?,
            )?
            .checked_add((shape.read_ops as usize).checked_mul(size_of::<Option<u16>>())?)?
            .checked_add(
                (shape.read_ops as usize)
                    .div_ceil(64)
                    .checked_mul(size_of::<u64>())?,
            )?
            .checked_add(Walks::charge(
                shape.read_ops,
                ServeCore::digest_row(shape.read_windows),
            )?)?
            .checked_add(events(shape).checked_mul(size_of::<ReadEvent<'a>>())?)?
            .checked_add(Seats::charge(shape, slots)?)?
            .checked_add(Parked::<'s, P>::bytes(config.follow, slots, peers))?
            .checked_add(Self::window_bytes(window))?
            .checked_add(HeldPairs::charge(peer_count)?)?;
        let table = RequestTable::<Request<ValidatedChunk<'a>, Put<'s, 'a, P>>>::metadata_bytes(
            slots, peers,
        )?;
        Some(OwnerCharges {
            keys: KeyRing::charge(peer_count).checked_add(PutPermits::charge(peer_count))?,
            request_table: table.checked_add(scratch)?,
            sessions: Sessions::charge(peers, config.caps.window),
            wire_slots: super::namespace::Namespace::<
                Request<ValidatedChunk<'a>, Put<'s, 'a, P>>,
                super::served::Outcome,
            >::charge(config.serve.slots, peers, slots)?,
            serve: ServeCore::charge(
                &config.serve,
                peers,
                slots,
                config.batch,
                shape.read_windows,
                shape.read_ahead,
            )?,
            put: PutCore::<'m>::charge(&config.put, (peers, slots), fragments)?.checked_add(
                Checker::<NicHold<'a>, Place>::charge(checks_capacity(&config.put), peer_count)?,
            )?,
        })
    }

    /// Bytes of a receive window of `window` keys, their tags and the lookahead.
    fn window_bytes(window: usize) -> usize {
        std::alloc::Layout::array::<Key>(window)
            .map_or(usize::MAX, |layout| layout.size())
            .saturating_add(
                std::alloc::Layout::array::<[u8; TAG_LEN]>(window)
                    .map_or(usize::MAX, |layout| layout.size()),
            )
            .saturating_add(size_of::<Preparation<'s, P>>())
    }

    /// The owner's counters, with the retained census and the storage's totals of evictions and of expiries taken
    /// at the call.
    pub fn report(&self) -> OwnerReport {
        let table = self.volume.table_report();
        let totals = self.volume.storage().maintain_totals();
        OwnerReport {
            wrong_operation: self.requests.wrong_operation(),
            parked: self.parked.report(),
            retained: RetainedCensus {
                buffers: self.volume.held_buffers(),
                commands: table.pending + table.abandoned,
                reservations: table.reservations,
                packets: self.receive.not_free(),
            },
            maintenance_evicted: totals.evicted,
            maintenance_expired: totals.expired,
            capture_lost: self.storage().capture_lost() as u64,
            ..self.report
        }
    }

    /// Adds `lost`, the tries of the capture mutex that one store job of the lane lost, to the owner's report. The
    /// serving duties call it once for each completion of a step or an open, at the completion's adoption.
    pub fn lane_lost(&mut self, lost: crate::storage::checkpoint::LostTries) {
        self.report.lane_lost.add(lost);
    }

    /// Checks `peer`'s configured PUT grant, which stays fixed across re-key.
    /// The check preserves request, session and storage state.
    ///
    /// # Errors
    ///
    /// [`Status::PermissionDenied`] for a peer the configuration did not grant PUT.
    pub fn put_permission(&self, peer: PeerId) -> Result<(), Status> {
        self.permits.check(peer)
    }

    #[inline]
    pub(super) fn waits_for_runs(&mut self) -> u32 {
        if self.put.live() == 0 {
            return 0;
        }
        self.run_waiters()
    }

    #[inline(never)]
    fn run_waiters(&mut self) -> u32 {
        let storage = self.volume.storage();
        self.put
            .waits_for_runs(&mut self.requests, |units| storage.takes_run(units))
    }

    pub fn put_report(&self) -> super::put::PutReport {
        self.put.report()
    }

    pub fn serve_report(&self) -> super::serve::ServeReport {
        self.serve.report()
    }

    pub fn volume_report(&self) -> crate::storage::VolumeReport {
        self.volume.report()
    }

    pub fn device_notes(&self) -> crate::storage::DeviceNotes {
        self.volume.device_notes()
    }

    pub fn run_bounds(&self) -> crate::storage::RunBounds {
        self.volume.run_bounds()
    }

    /// The volume's recovery report; see [`Volume::recovery_report`](crate::storage::Volume::recovery_report).
    pub fn recovery_report(&self) -> crate::storage::RecoveryReport {
        self.volume.recovery_report()
    }

    pub fn open_reason(&self) -> crate::storage::OpenReason {
        self.volume.open_reason()
    }

    /// The volume's metadata outcome; see [`Volume::metadata_outcome`](crate::storage::Volume::metadata_outcome).
    pub fn volume_metadata_outcome(&self) -> crate::storage::MetadataOutcome {
        self.volume.metadata_outcome()
    }

    /// What the tenure reports of a warm load, for an attach whose metadata outcome is
    /// `Unloadable`, `Collided` or `MetadataFailed`: the outcome's label, the retention account once the load's
    /// stage recorded one, and the attach's completed reads. An `Unloadable` attach reports its refusal beside
    /// them, the warm report's cause where it names `Saved`, `Limit` or `Clock`, the three causes an entry codes,
    /// and the class of the clock's reason beside the cause
    /// `Clock`. A load refused with the cause `Clock` records its reason: the warm load gives that cause only for
    /// the verdicts `ClockReason::of` names, a malformed pair reading `Saved` and an expired one being left out,
    /// so the class stands beside that cause. A `Collided` or `MetadataFailed` attach reports no refusal, no cause
    /// and no class, and reports the load only once its account is decided, by its stage or by its commit, so a
    /// load that failed ahead of its stage reports nothing.
    /// [`Self::report_entry_at`] reads the same values, so the owner's entry and the final entry of a bring-up held
    /// on the load agree.
    pub fn refused_load(&self) -> Option<crate::failover::report::RefusedLoad> {
        use crate::storage::MetadataOutcome;
        let outcome = self.volume.metadata_outcome();
        let retention = self.retention();
        let warm = self.volume.recovery_report().warm;
        let (refusal, cause, class) = match outcome {
            MetadataOutcome::Unloadable(refusal) => {
                debug_assert!(
                    warm.cause != Some(crate::storage::LoadCause::Clock) || warm.reason.is_some(),
                    "a load refused with the cause `Clock` records its reason"
                );
                let class = warm.reason.map(crate::failover::report::ClockClass::from);
                let coded =
                    |cause: &crate::storage::LoadCause| *cause != crate::storage::LoadCause::Later;
                (Some(refusal), warm.cause.filter(coded), class)
            }
            MetadataOutcome::Collided | MetadataOutcome::MetadataFailed if retention.is_some() => {
                (None, None, None)
            }
            _ => return None,
        };
        Some(crate::failover::report::RefusedLoad {
            metadata: crate::failover::report::Metadata::from(&outcome),
            refusal,
            cause,
            class,
            retention,
            served: self.volume.counters().complete,
        })
    }

    /// The warm load's retention account, present once the load reached its deciding result with the account
    /// recorded.
    fn retention(&self) -> Option<crate::failover::report::Retention> {
        let decided = self.volume.warm_decided();
        decided.then(|| crate::failover::report::Retention::of(&self.volume.recovery_record()))
    }

    #[cfg(test)]
    pub(crate) fn warm_committed(&self) -> bool {
        self.volume.warm_decided()
            && self.volume.metadata_outcome() == crate::storage::MetadataOutcome::Open
    }

    /// Whether the attach's warm load reached its deciding result with its account recorded; see
    /// `Volume::warm_decided`.
    #[cfg(test)]
    pub(crate) fn warm_decided(&self) -> bool {
        self.volume.warm_decided()
    }

    /// Every command the volume accepted with the owner its token was bound to; see `Volume::bound_tokens`.
    #[cfg(test)]
    pub(crate) fn volume_bound(
        &self,
    ) -> (
        &[(crate::storage::CommandToken, crate::storage::Bound)],
        bool,
    ) {
        self.volume.bound_tokens()
    }

    /// See `volume_fixture::forwarded_root`.
    #[cfg(test)]
    pub(crate) fn forwarded_root(
        &self,
        slot: crate::storage::Slot,
    ) -> Option<crate::storage::volume_fixture::RootProbe> {
        crate::storage::volume_fixture::forwarded_root(&self.volume, slot)
    }

    /// See `Volume::root_returned`.
    #[cfg(test)]
    pub(crate) fn root_returned(&self, slot: crate::storage::Slot) -> bool {
        self.volume.root_returned(slot)
    }

    /// See `PutCore::track_validated`.
    #[cfg(test)]
    pub(crate) fn track_put_validation(&mut self) {
        self.put.track_validated();
    }

    /// See `PutCore::validated`.
    #[cfg(test)]
    pub(crate) fn put_validated(&self) -> (&[super::put::Validation], bool) {
        self.put.validated()
    }

    /// Bytes the last turn's copies and resend comparisons charged against its copy budget.
    #[cfg(test)]
    pub(crate) fn put_turn_copy_bytes(&self) -> usize {
        self.put.turn_copy_bytes()
    }

    #[cfg(test)]
    pub(crate) fn receive_pool(&self) -> &'m PacketPool<'a> {
        self.receive
    }

    /// Steps the last maintenance call was funded with, and the calls of the tenure funded with more than the storage's minimum.
    #[cfg(test)]
    pub(crate) fn maintain_funded(&self) -> (usize, u64) {
        self.maintain_funded
    }

    /// Steps the last turn's maintenance call spent, zero for a turn that made none, and whether its allowance stopped the call in front of a stage it could not fund.
    #[cfg(test)]
    pub(crate) fn maintain_spent(&self) -> (usize, bool) {
        self.maintain_spent
    }

    /// The parked GETs as a test observes them.
    #[cfg(test)]
    pub(super) fn parked_view(&self) -> super::parked::ParkedView {
        let mut view = self.parked.view();
        view.deadlines = view
            .entries
            .iter()
            .map(|(id, _, _)| {
                self.requests
                    .serve(*id)
                    .map_or(0, |serve| serve.deadline_us())
            })
            .collect();
        view
    }

    /// GETs parked now.
    #[cfg(test)]
    pub(crate) fn parked_count(&self) -> u32 {
        self.parked.count()
    }

    /// Visits and check observations the last turn's wake and detach pass made.
    #[cfg(test)]
    pub(crate) fn wake_visits(&self) -> u32 {
        self.parked.visits()
    }

    /// Receive batches and storage ticks the last turn ran.
    #[cfg(test)]
    pub(crate) fn turn_stages(&self) -> (u32, u32) {
        self.turn_stages
    }

    /// `pass_visits()` returns lifetime read-visit counts: `.0` for the ended pass and `.1` for the grant pass.
    #[cfg(test)]
    pub(crate) fn pass_visits(&self) -> (u64, u64) {
        self.pass_visits
    }

    #[cfg(test)]
    pub(crate) fn release_asks(&self) -> u64 {
        self.release_asks
    }

    #[cfg(test)]
    pub(crate) fn reply_rounds(&self) -> u64 {
        self.reply_rounds
    }

    /// `staged_digests()` returns the fragment-index marks of the DATA frames the send batches pulled: `.0` for frames that carried a body digest and `.1` for frames that carried none.
    #[cfg(test)]
    pub(crate) fn staged_digests(&self) -> (u64, u64) {
        self.staged_digests
    }

    /// Whether the last turn's PUT core admitted a placement as a run waiter under the cap.
    #[cfg(test)]
    pub(crate) fn run_wait_woke(&self) -> bool {
        self.run_wait_woke
    }

    #[cfg(test)]
    pub(crate) fn check_marked_waiters(&self) -> Result<(), String> {
        self.put.check_marked_waiters(&self.requests)
    }

    #[cfg(test)]
    pub(super) fn put_window_rests(&mut self, resting: bool) {
        self.put.window_rests(resting);
    }

    #[cfg(test)]
    pub(crate) fn check_put_holding(&self) -> Result<(), String> {
        self.put.check_holding(&self.requests)
    }

    #[cfg(test)]
    pub(crate) fn put_lends(&self) -> bool {
        self.put.lends()
    }

    #[cfg(test)]
    pub(crate) fn volume_write_room(&self) -> usize {
        self.volume.write_room() as usize
    }

    /// See `Volume::bound_open_writes`.
    #[cfg(test)]
    pub(crate) fn bound_open_writes(&mut self, most: u32) {
        self.volume.bound_open_writes(most);
    }

    #[cfg(test)]
    pub(crate) fn put_peer_share(&self) -> usize {
        self.put.peer_share() as usize
    }

    #[cfg(test)]
    pub(crate) fn put_admission_order(&self) -> Vec<u32> {
        self.put.admission_order()
    }

    /// Checks the parked GETs against the request census: each parked request is live in the namespace and bound to no read, the parked count is at most the live requests, each peer's parked count is at most its live requests, and the parked table's due set and fill tracking match its entries.
    #[cfg(test)]
    pub(crate) fn check_parked_census(&self) -> Result<(), String> {
        self.parked.check_tracking()?;
        let view = self.parked.view();
        for &(id, peer, _) in &view.entries {
            if self.requests.serve(id).is_none() {
                return Err(format!("parked {id:?} is not a live GET"));
            }
            if self.bound[usize::from(id.slot())].is_some_and(|read| read.request == id) {
                return Err(format!("parked {id:?} is also bound to a read"));
            }
            let share = self.requests.table().peer_census(peer);
            let parked = view.by_peer[usize::from(peer.0)];
            if parked > share.active + share.draining {
                return Err(format!("{peer:?} parks {parked} beyond its {share:?}"));
            }
        }
        let census = self.requests.census();
        if view.count as usize != view.entries.len() || view.count > census.live() {
            return Err(format!("{} parked beside {census:?}", view.count));
        }
        Ok(())
    }

    /// Runs the driver's housekeeping once the volume's attach gate passed, through [`Volume::service_disk`]; see [`Disk::service`].
    pub fn service_disk(&mut self) {
        self.volume.service_disk();
    }

    /// The owner's live requests, active and draining.
    pub fn census(&self) -> super::requests::RequestCensus {
        self.requests.census()
    }

    /// The lifetime count includes completed GETs, errors, GETs superseded after all their fragments were sent,
    /// and each admitted PUT that reached its published or failed terminal, which queues the PUT's result or error for
    /// its peer. A request counts once, at that point, so the count holds still while requests wait on the device
    /// or on a fill, and a datagram that ends no request adds nothing.
    pub fn answered(&self) -> u64 {
        let (serve, put) = (self.serve.report(), self.put.report());
        serve.completed
            + serve.superseded_whole
            + serve.given_up
            + serve.errors
            + put.published
            + put.failed_timed_out
            + put.cancelled
            + put.failed_other
    }

    /// The session table's counters.
    #[cfg(test)]
    pub(crate) fn session_report(&self) -> super::session::SessionReport {
        self.sessions.report()
    }

    /// The epoch of `peer`'s active session at this owner, if any.
    #[cfg(test)]
    pub(crate) fn session_epoch(&self, peer: PeerId) -> Option<u64> {
        self.sessions.active(peer).map(|admitted| admitted.epoch)
    }

    #[cfg(test)]
    pub(crate) fn set_deferral_window(&mut self, window: u64) {
        self.volume.set_deferral_window(window);
    }

    /// Sets the work each later GET's lookup and join spend, below what start admits when a case needs it. The same member funds each later check and visit of the wake pass and gates a lone GET's lookahead. Start read the configured value: the receive window keeps the width start gave it, and the PUT core the copy start gave it.
    #[cfg(test)]
    pub(crate) fn set_lookup_work(&mut self, work: usize) {
        self.config.lookup_work = work;
    }

    #[cfg(test)]
    pub(crate) fn end_sessions(&mut self) {
        self.sessions.end_sessions();
    }

    #[cfg(test)]
    pub(crate) fn set_serving_clock(&mut self, clock: Box<dyn crate::storage::ServingClock>) {
        self.volume.set_serving_clock(clock);
    }

    /// See `Volume::assume_warm`.
    #[cfg(test)]
    pub(crate) fn assume_warm(
        &mut self,
        load: crate::storage::SlotLoad,
        coverage: std::sync::Arc<crate::storage::page_coverage::Coverage>,
    ) -> Result<(), ()> {
        self.volume.assume_warm(load, coverage)
    }

    /// The live requests charged to `peer`'s share.
    #[cfg(test)]
    pub(crate) fn peer_census(&self, peer: PeerId) -> super::requests::PeerCensus {
        self.requests.table().peer_census(peer)
    }

    #[cfg(test)]
    pub(super) fn request_slot(
        &self,
        peer: PeerId,
        slot: u16,
    ) -> Option<super::namespace::WireSlot<super::served::Outcome>> {
        self.requests.slot(peer, slot)
    }

    #[cfg(test)]
    pub(super) fn put_occupancy(&self) -> super::put::Occupancy {
        self.put.occupancy(&self.requests)
    }

    /// See [`PutCore::ready_lanes`](super::put::PutCore::ready_lanes).
    #[cfg(test)]
    pub(super) fn put_ready_lanes(&self) -> Vec<(u32, usize)> {
        self.put.ready_lanes(&self.requests)
    }

    /// See `Volume::unwound_writes`.
    #[cfg(test)]
    pub(super) fn unwound_writes(&self) -> u32 {
        self.volume.unwound_writes()
    }

    /// The live PUTs whose fill waits for a free run, read from their stages, an independent check on the PUT core's count.
    #[cfg(test)]
    pub(super) fn waiting_placements(&self) -> u32 {
        super::put::waiting_placements(&self.requests)
    }

    /// See [`RequestTable::start_slot_at`].
    #[cfg(test)]
    pub(super) fn start_request_slot_at(&mut self, slot: u16, generation: u64) {
        self.requests.start_slot_at(slot, generation);
    }

    /// See [`Namespace::forget_unbound`](super::namespace::Namespace::forget_unbound).
    #[cfg(test)]
    pub(super) fn forget_unbound_requests(&mut self) {
        self.requests.forget_unbound();
    }

    /// See [`ServeCore::live_gets`].
    #[cfg(test)]
    pub(super) fn live_gets(&self) -> u32 {
        self.serve.live_gets()
    }

    #[cfg(test)]
    pub(super) fn common_held(&self) -> u32 {
        self.serve.common_held()
    }

    /// The volume's read operation records a read holds now.
    #[cfg(test)]
    pub(super) fn read_live(&self) -> u32 {
        self.volume.read_shape().read_live
    }

    /// See [`ServeCore::lift_get_bound`].
    #[cfg(test)]
    pub(super) fn lift_get_bound(&mut self) {
        self.serve.lift_get_bound();
    }

    #[cfg(test)]
    pub(super) fn expected_at(&self) -> Option<u64> {
        self.volume.expected_at()
    }

    /// Reconfiguring the byte limit preserves `seats.out`.
    #[cfg(test)]
    pub(super) fn bound_gets(&mut self, bytes: Option<u64>) {
        self.volume.bound_gets(bytes);
        let shape = self.volume.read_shape();
        let backed = gets_backed(
            shape.read_ops,
            shape.response_buffers,
            buffers_a_read(shape.read_ahead, shape.record_commands),
            bytes.is_some(),
        );
        let out = self.seats.out;
        self.seats = Seats::new(&shape, backed, self.config.request_slots);
        self.seats.out = out;
    }

    #[cfg(test)]
    pub(super) fn get_waits(&self) -> [usize; 2] {
        [self.seats.waits[0].len(), self.seats.waits[1].len()]
    }

    #[cfg(test)]
    pub(crate) fn get_limits(&self) -> (u32, u64, u32) {
        self.seats.most
    }

    #[cfg(test)]
    pub(crate) fn gets_out(&self) -> (u32, u64, u32) {
        self.seats.out
    }

    /// One turn at `now_us`, which is also the volume's tick value; it does bounded, nonblocking work outside the warm
    /// bootstrap, whose ticks the `volume` module's Tick bounds state, and outside a recovery of its transport's
    /// device: that recovery holds the turn's reclaim for its pause, and where it restarted the device the turn
    /// then ends there, since `now_us` was read before the hold; behind a recovery that closed the transport the
    /// turn goes on and receives nothing.
    ///
    /// A turn ends behind a recovery only where the turn before it did not end so. The second such turn in a row
    /// goes on through every stage at its `now_us`, so a request it admits, a frame it sends for the first time
    /// or one it resends counts its wait from before that recovery's pause. Of any two turns in a row at least
    /// one therefore runs the stages: a device that is
    /// recovered at every reclaim does not keep the owner from its storage tick, its observations of the
    /// authority, its receive and sends, or the close of a closed owner's volume.
    pub fn poll(&mut self, now_us: u64) {
        self.observe_unwind();
        self.armed = true;
        self.observe_gap(now_us);
        self.turn_start = self.turn_sources();
        (self.turn_ended, self.turn_begun, self.turn_fragment) = (false, false, false);
        self.answered = 0;
        // The volume counts the turn's payload commands against the PUT core's command allowance, so its flushes submit at most that many runs and the rest wait for the next turn.
        let commands = u32::try_from(self.config.put.commands).unwrap_or(u32::MAX);
        self.volume.begin_write_turn(commands, now_us);
        // Device returns arrive through the transport even while the owner is closed, so draining requests release; taking them first lets this turn's ACKs and reap drop the chunks they free.
        self.transport.reclaim();
        #[cfg(test)]
        {
            self.turn_stages = (0, 0);
        }
        // A recovery inside the reclaim held this thread and restarted the device, so `now_us` lies before what the restarted device took since and before every completion that came meanwhile. The turn ends here, and the next one runs at a time read behind the hold: a request admitted now would count its wait from before the hold and end `TimedOut` with its client's wait unspent. A turn ends here only where the turn before it did not: the second recovering turn in a row goes on at its `now_us`, since an owner that ended every turn here would run none of its stages while its device recovered at each reclaim.
        let recovered = self.transport.recovered();
        if recovered {
            self.serve.forget_exceeded();
            self.exceeded_late = false;
        }
        self.ended_behind_recovery = recovered && !self.ended_behind_recovery;
        if self.ended_behind_recovery {
            self.end_turn_sources();
            self.armed = false;
            return;
        }
        // The PUT core's turn begins behind the early end. A turn that ended there ran no PUT, so the turn that lends nothing, which a PUT below its peer's share asked for in the turn before, is this one.
        self.put.begin_turn();
        self.put.rest_pair(&mut self.volume);
        self.volume.poll_terminals(now_us, &self.events);
        self.observe_authority(now_us);
        #[cfg(test)]
        step(Step::Turn);
        self.publish_ended(now_us);
        self.seat_waiting(now_us);
        if self.admission != Admission::Closed {
            #[cfg(test)]
            {
                self.turn_stages.0 += 1;
                step(Step::Received);
            }
            self.receive_batch(now_us);
        }
        if !self.verdicts_wait() {
            self.take_verdicts(now_us);
        }
        if self.put.has_checked() {
            self.put.take_checked(
                &mut self.requests,
                &mut self.serve,
                &mut self.volume,
                self.receive,
                now_us,
            );
        }
        self.serve.tick(&mut self.requests, now_us);
        if self.put.owes_progress() {
            self.put.tick(&mut self.requests, &mut self.serve, now_us);
        }
        self.cancel_ended();
        self.wake(now_us);
        // Chunks whose last device reference returned drop before drain and grants read the retained counts; a holder's chunk becomes droppable only after such a return, which the pool's count records.
        let holds_ended = self.volume.response_holds_ended();
        if holds_ended != self.reaped_at {
            self.reaped_at = holds_ended;
            // A reap drops chunks only from the holding requests, and a dropped chunk frees a buffer for the read's next command, so the grant pass visits those requests' reads.
            for (wanting, holding) in self.wanting.iter_mut().zip(self.serve.holding_slots()) {
                *wanting |= *holding;
            }
            self.serve.reap(&mut self.requests);
            self.regrant = true;
            // Releasing after the reap lets a waiting GET start its read before this turn's grant pass.
            if self.serve.waiting() > 0 {
                self.release(now_us);
            }
        }
        self.grant();
        #[cfg(test)]
        {
            self.turn_stages.1 += 1;
        }
        self.volume.uploads_owe(self.checks.owes());
        {
            let Self {
                volume,
                events,
                walks,
                ring,
                by_op,
                bound,
                serve,
                requests,
                sessions,
                config,
                ..
            } = self;
            let session = |op: ReadOp| {
                let id = request_of(by_op, bound, op)?;
                read_session(serve, requests, sessions, id)
            };
            let mut lent = Lent {
                walks,
                ring,
                endpoint: config.endpoint,
                session,
            };
            #[cfg(test)]
            step(Step::Hits);
            volume.poll_storage_folding(now_us, events, &mut lent);
        }
        self.observe_authority(now_us);
        self.deliver(now_us);
        if self.set_aside > 0 {
            self.take_behind_hits(now_us);
            self.take_verdicts(now_us);
        }
        #[cfg(test)]
        step(Step::Progress);
        if self.held.unremoved() != 0 {
            self.remove_waiting();
        }
        if self.put.owes_progress() {
            self.put.progress(
                &mut self.requests,
                &mut self.serve,
                &mut self.volume,
                self.receive,
                self.coverage.as_ref(),
                now_us,
            );
            if self.put.granted_ahead() {
                self.take_granted_ahead(now_us);
            }
            let company = self.put.take_company(self.volume.uploads_writing());
            self.volume.expect_company(company);
        }
        // Runs opened during PUT progress can submit in the same turn while payload allowance remains.
        self.volume.flush_writes();
        // The refusal mark accumulates across flushes. `fail_refused` handles marked refusals after the turn's final flush and before its send round.
        if self.volume.refusal_saved() {
            self.put
                .fail_refused(&mut self.requests, &mut self.serve, &self.volume, now_us);
            let _ = self.volume.take_refusal_saved();
        }
        self.volume.ring();
        if self.put.owes_acks() {
            self.put.flush_acks(&mut self.requests, &mut self.serve);
        }
        if self.admission == Admission::Closed {
            if !self.quiesced() {
                self.quiesce = Some(self.volume.close_for_terminals());
            }
        } else {
            self.send_batch(now_us);
            self.offer_kept();
            if self.foreign_waiting > 0 {
                self.answer_foreign(now_us);
            }
        }
        // A longer body's fragments stay for a further turn while the body has a write command to send that their hand-over would delay.
        if self.handed > 0 && !(self.turn_fragment && self.body_unsent().is_some()) {
            self.hand_over(now_us);
        }
        if self.put.take_whole() {
            self.volume.expect_publication(now_us);
        }
        self.release(now_us);
        if now_us >= self.timed_at_us {
            self.timed(now_us);
        }
        let released = self.put.take_released();
        self.run_wait_woke = self.put.take_run_waiter();
        if released || self.run_wait_woke {
            self.maintain_rest_until_us = None;
        }
        if self.put.take_lost() {
            self.admission.lose();
        }
        self.maintain(now_us);
        let waiting = self.waits_for_runs();
        if waiting > 0 && self.admission != Admission::Closed {
            self.volume.hasten_returns(waiting);
        }
        self.end_turn_sources();
        self.armed = false;
        #[cfg(test)]
        debug_assert_eq!(self.put.check_waits(&self.requests, &self.volume), Ok(()));
        #[cfg(test)]
        debug_assert_eq!(self.put.check_rest(&self.volume), Ok(()));
    }

    #[cold]
    #[inline(never)]
    fn timed(&mut self, now_us: u64) {
        if let Some(late_us) = now_us.checked_sub(self.serve.control_due_us()) {
            // The step waits for the answer of its own ask: a count as old as an interval would cut the rate twice for one rise. So the answer of an ask whose step ended without it is dropped, and the next turn asks anew.
            match self.transport.egress_exceeded() {
                Poll::Ready(_) if std::mem::take(&mut self.exceeded_late) => {}
                Poll::Ready(exceeded) => self.serve.control(now_us, exceeded),
                Poll::Pending if late_us >= Shaper::CONTROL_US => {
                    self.exceeded_late = true;
                    self.serve.control(now_us, None);
                }
                Poll::Pending => {}
            }
        }
        if now_us >= self.service_at_us {
            let serviced = self.volume.service_asked(!self.service_waits);
            self.service_waits = serviced == Some(true);
            let rest = match serviced {
                Some(false) => STATISTICS_US,
                Some(true) | None => SERVICE_US,
            };
            self.service_at_us = now_us.saturating_add(rest);
        }
        self.timed_at_us = self.serve.control_due_us().min(self.service_at_us);
    }

    /// State or token changes retire buffered work before a new incarnation can send it, but for one reply. On the step from `Recovering` to `Serving` under one token, equal in every field, a peer's waiting CHALLENGE that still names its pending handshake's epoch, nonces and caps stays queued with the bootstrap sequence it echoes: the owner took its HELLO in the custody of the token that now serves and sent no bootstrap reply under it, and the send admits the reply under that serving token alone. The first observation of a withdrawal cause ends every session and starts the readiness withdrawal, whatever state the machine reached since; each call makes one nonblocking pool gate attempt until the withdrawal completes, so the owner's turn never waits on another thread's hold.
    #[inline]
    fn observe_authority(&mut self, now_us: u64) {
        let seen = (self.volume.authority_state(), self.volume.serving_token());
        if seen != self.authority_seen {
            self.authority_moved(seen, now_us);
        }
        if self.close_effects == CloseEffects::Awaiting
            && self.volume.authority_withdrawal().is_some()
        {
            self.sessions.end_sessions();
            self.close_effects = CloseEffects::GateOwed;
        }
        if self.close_effects == CloseEffects::GateOwed && self.volume.storage().try_withdraw() {
            self.close_effects = CloseEffects::Applied;
        }
    }

    /// Out-of-line retirement keeps the hot path in [`observe_authority`](Self::observe_authority) small.
    #[cold]
    #[inline(never)]
    fn authority_moved(
        &mut self,
        seen: (
            crate::failover::serving::State,
            Option<crate::failover::serving::Token>,
        ),
        now_us: u64,
    ) {
        let tenure = seen.1.map(super::owner_view::tenure_of);
        let withdrawn = matches!(
            seen.0,
            crate::failover::serving::State::Closed | crate::failover::serving::State::Withdrawn
        );
        if tenure != self.authority_seen.1.map(super::owner_view::tenure_of) || withdrawn {
            self.sessions.end_sessions();
        }
        let kept_edge = self.authority_seen.0 == crate::failover::serving::State::Recovering
            && seen.0 == crate::failover::serving::State::Serving
            && seen.1.is_some()
            && seen.1 == self.authority_seen.1;
        for peer in 0..self.peers {
            let challenge = self.pending_challenge(PeerId(peer)).filter(|_| kept_edge);
            self.retire_peer(PeerId(peer), now_us, Some(FillFailure::Closed));
            if let Some(challenge) = challenge {
                self.reply(challenge);
            }
        }
        // The first observation past a `Basis::Record` crossing anchors a bound view to the session's active
        // volume, so a status or an ownership reply built before the next view names that volume alone.
        if self.authority_seen.0 == crate::failover::serving::State::PreBoundary
            && self.volume.window_basis() == Some(crate::storage::Basis::Record)
        {
            let active = self.volume.tenure().active();
            self.ownership_view.rebind(active);
        }
        self.authority_seen = seen;
        self.maintain_full = false;
        if let Some(exit) = self.exit.as_mut().filter(|_| withdrawn) {
            exit.withdrawn();
        }
    }

    /// The caller must verify that `owner` binds the record's host to its attachment identifier. A `None` read is one
    /// that returned no value, a store timeout or an unavailable store, and is no evidence. An observation in which
    /// both reads returned a value sets the owner's serving judgment, a returned read that contradicts the view clears
    /// it whatever the other read returned, and a deposition a returned read shows withdraws the tenure. A caller passes a record the store refused for its contents to the authority as a withdrawal cause.
    /// The own volume's record that names another shard than the session's, returned beside a shard read that
    /// returned no value, is such a deposition (HOLD-UNDER-NAMED-SHARD in `failover::flip`): the tenure withdraws
    /// `Cause::Flipped` with no flip request.
    /// On [`Basis::Record`](crate::storage::Basis::Record) the view judges the record against the session's active
    /// volume.
    pub fn observe_shard_view(
        &mut self,
        own: crate::failover::records::VolumeId,
        shard: Option<&crate::storage::store::Read<crate::failover::records::ShardRecord>>,
        volume: Option<&crate::storage::store::Read<crate::failover::records::VolumeRecord>>,
        owner: Option<(
            crate::failover::records::Host,
            crate::failover::identity::Exhid,
        )>,
        now_us: u64,
    ) {
        let session = self.volume.tenure();
        let (own, misbound) = match self.volume.window_basis() {
            Some(crate::storage::Basis::Record) => {
                let active = session.active();
                self.ownership_view.anchor(active);
                (active, own != active)
            }
            _ => (own, false),
        };
        let observed = self
            .ownership_view
            .observe(session, own, shard, volume, owner, now_us);
        let unnamed = misbound.then_some(crate::failover::serving::Cause::HolderVolume);
        if let Some(cause) = observed.or(unnamed) {
            self.authority_event(crate::failover::serving::Event::Withdraw(cause), now_us);
        }
        if let Some(exit) = self.exit.as_mut() {
            let authority = self.volume.authority_report();
            let shard = shard.map(crate::storage::store::Read::value);
            match self.handoff {
                Some(Handoff::Outstanding { .. }) => exit.observe_outstanding(&authority, shard),
                Some(Handoff::Committed) => exit.observe_handoff(&authority, shard),
                None => exit.observe(&authority, shard),
            }
        }
    }
    pub fn authority_report(&self) -> crate::storage::AuthorityReport {
        self.volume.authority_report()
    }

    /// The availability withhold's inputs, read without a clock sample.
    pub(crate) fn withhold(&self) -> crate::failover::withhold::Withhold {
        self.volume.withhold_inputs()
    }

    pub fn poll_report(
        &self,
    ) -> Result<crate::storage::PolledReport, crate::storage::PolledRefusal> {
        self.volume.poll_report()
    }

    /// `polled`, a value [`Self::poll_report`] returned, or `NotSole::Unreadable` for a Report submitted at or before
    /// the last clock fault's deadline sample
    /// ([`Volume::polled_since_fault`](crate::storage::Volume::polled_since_fault)).
    pub fn polled_since_fault(
        &self,
        polled: Result<crate::storage::PolledReport, crate::storage::PolledRefusal>,
    ) -> Result<crate::storage::PolledReport, crate::storage::PolledRefusal> {
        self.volume.polled_since_fault(polled)
    }

    /// The serving clock's reading at the authority's latest deadline sample, the time base of
    /// `Event::Refresh` and `Event::ReadFailed`.
    pub fn serving_sample(&self) -> u64 {
        self.volume.serving_sample()
    }

    /// The owner's poll over `report` and the `reads` the caller sent at the serving-clock sample `sent_at`
    /// ([`Self::serving_sample`]) after it took `report`: a tenure withdrawn with `Cause::Unverified` measures the
    /// Report's age at that sample, as [`Volume::owner_poll`](crate::storage::Volume::owner_poll) states.
    pub fn owner_poll(
        &mut self,
        holder: &crate::failover::poll::Holder,
        report: Result<&crate::failover::evidence::Report<'_>, crate::storage::PolledRefusal>,
        reads: &crate::failover::poll::Reads<'_>,
        sent_at: u64,
        now_us: u64,
    ) -> crate::failover::poll::Verdict {
        self.observe_unwind();
        let target = self.tenure().target();
        let verdict = match self.volume.serving_token() {
            Some(token) => {
                let own = crate::failover::evidence::Pair {
                    exhid: token.exhid,
                    key: token.key,
                };
                self.volume
                    .owner_poll(holder, target, own, report, reads, sent_at)
            }
            None => crate::failover::poll::Verdict::Unobserved,
        };
        self.observe_authority(now_us);
        verdict
    }

    /// The owner's reclaim step after [`Self::owner_poll`] returned `verdict` over `report` and `volume`:
    /// [`Volume::owner_reclaim`](crate::storage::Volume::owner_reclaim) for this tenure's serving pair. It returns the
    /// ended pairs the caller drops from `volume` through its store lane, and none without a serving token.
    pub fn owner_reclaim(
        &mut self,
        standby: &crate::failover::reconcile::StandbyGate,
        holder: &crate::failover::poll::Holder,
        verdict: &crate::failover::poll::Verdict,
        report: Result<&crate::failover::evidence::Report<'_>, crate::storage::PolledRefusal>,
        volume: &crate::failover::records::VolumeRecord,
    ) -> Vec<crate::failover::evidence::Pair> {
        self.observe_unwind();
        if self.poisoned() {
            return Vec::new();
        }
        self.volume
            .owner_reclaim(standby, holder, verdict, report, volume)
    }

    /// The host report's entry for the owner's volume at `now_us`, from the owner's own state and the driver's
    /// `observed` part, or `None` before a shard view observation names the volume. `now_us` is the turn clock that
    /// [`Self::observe_shard_view`] and [`Self::checkpoint_current`] receive, which the checkpoint age counts on;
    /// the writer's seal stamp is a separate wall-clock reading. The entry holds the values at this call, and sealing
    /// refreshes none. `now_us` also dates the recovery part's age and selects the recovery I/O share's window that
    /// `full` reads.
    ///
    /// The last observed records give the role, the volume state, the checkpoint and its age, `named`, and the
    /// history pressure, which reads the last accepted shard record over the layout of the last own-volume read
    /// while that record names the own volume active. The owner's state gives the authority fields, the registrant
    /// judgment and hold of the last evaluated Report, the readiness word, the metadata outcome and the warm load's
    /// refusal, the recovery times, unavailable for an attach whose first observation preceded its first tick, and
    /// the retention account of the attach's recovery report, the recovery I/O share's peak window, the live
    /// attaches of the last own-volume read, the coverage page census, the suffix backlog on the platform clock,
    /// the held INVALIDATEs with the INVALIDATED answers kept for a full reply ring, and the attach's read counts: its complete reads, and its reads that failed their
    /// identity or checksum check. A first extent's key mismatch, which the read answers `Missing`, counts among
    /// the failed reads, and a fingerprint's collision counts as one. The retention account is present once the
    /// warm load commits, or ends `Unloadable`, `Collided` or `MetadataFailed` after its stage recorded the
    /// decoded load's account, and then fixed for the attach.
    /// The volume's clock report supplies the tenure's absent-pair count.
    /// `observed` gives the enumeration, the store alarm and counts, the recovery status, the capture counts, the
    /// quarantine gauge, the owed publication as `publication_due`, the roll flags, and the `spent` flag, which the
    /// entry copies directly; a quarantine gauge whose count exceeds its limit reads unavailable.
    /// The attach's counts restart with each tenure. An `Unloadable` attach reports its refusal, and the warm
    /// report's cause where it names one. An attach that opened cold reports the refusal and cause of the recovery
    /// status's cold-fallback record when the record's drop stands at a lower `E` of the attach's generation and
    /// owner (`RecoveryStatus::fallen_back_behind`).
    pub fn report_entry(
        &self,
        now_us: u64,
        observed: &crate::failover::report::Observed,
    ) -> Option<crate::failover::report::VolumeEntry> {
        self.ownership_view.recorded()?;
        self.report_entry_at(self.volume.authority_report(), now_us, observed)
    }

    /// [`Self::report_entry`] with the authority fields of `authority`, a report [`Self::authority_report`] returned
    /// since the owner's state last changed. The call reads no serving clock, so a caller that dates other values
    /// by `authority` publishes them and the entry at one reading.
    pub fn report_entry_at(
        &self,
        authority: crate::storage::AuthorityReport,
        now_us: u64,
        observed: &crate::failover::report::Observed,
    ) -> Option<crate::failover::report::VolumeEntry> {
        use crate::failover::records::MAX_ATTACHED;
        use crate::failover::report::{
            Backlog, Coverage, Exceeded, ExitTracker, Gauge, GetRefusals, Hold, Holdings, Metadata,
            Pressure, PutRefusals, Recovery, RecoveryIo, RecoveryTimes, Refusal, Registrants,
            StoreOutcomes, VolumeEntry, Watermark, Withdrawal,
        };
        let recorded = self.ownership_view.recorded()?;
        let recovery = self.volume.recovery_record();
        let (io_peak, io_saturated) = self.volume.recovery_io_peak();
        let reads = self.volume.counters();
        let late = self.volume.authority_report_counts().given_up;
        let metadata = self.volume.metadata_outcome();
        let census = self.coverage.as_ref().and_then(Fencing::census);
        let puts = self.put.report();
        let device = self.volume.report();
        let gauge = |used: usize, limit: usize| Gauge::known(used as u64, limit as u64);
        let cold = metadata == crate::storage::MetadataOutcome::Open && !self.volume.warm_decided();
        let attach = self.volume.tenure().target();
        let fell_back = (observed.recovery.filter(|_| cold))
            .and_then(|status| status.fallen_back_behind(attach));
        // A cold-fallback record names no class: the fallback drops a checkpoint only behind the cause `Saved` or
        // `Limit` and holds on every other (`decide` in `host::fallback`).
        let (load_refusal, load_cause, clock_class) = match self.refused_load() {
            Some(load) => (load.refusal, load.cause, load.class),
            None => (
                fell_back.map(|fell_back| fell_back.refusal),
                fell_back.map(|fell_back| fell_back.cause),
                None,
            ),
        };
        Some(VolumeEntry {
            volume: recorded.volume,
            shard: self.volume.tenure().shard(),
            role: recorded.role,
            tenure: Some(authority.tenure),
            volume_state: recorded.state,
            serving: Some(authority.state),
            withheld: authority.withheld,
            // No attach ends quarantined, so bit 1 of the entry's flags byte stays zero in the report's wire layout.
            quarantine: false,
            flip: authority.flip.is_some(),
            spent: observed.spent,
            withdrawal: authority.withdrawal.map(Withdrawal::from),
            refusal: authority.refusal.map(Refusal::from),
            enumeration: observed.enumeration,
            watermark: observed
                .alarm
                .map_or(Watermark::Unavailable, Watermark::from),
            report_age_us: authority.report_age_us,
            own_records: authority.own_records,
            checkpoint: recorded.named_since.map(|(checkpoint, _)| checkpoint),
            checkpoint_age_us: recorded
                .named_since
                .and_then(|(_, at)| now_us.checked_sub(at)),
            captures: observed.captures,
            exit: self.exit.as_ref().and_then(ExitTracker::last),
            ended_exit: None,
            witness: None,
            pressure: Pressure {
                quarantine: match observed.quarantine {
                    Gauge::Known { used, limit } => Gauge::known(used, limit.get()),
                    Gauge::Unavailable => Gauge::Unavailable,
                },
                ..Pressure::recorded(
                    recorded.shard,
                    recorded
                        .layout
                        .filter(|_| recorded.shard.is_some_and(|r| r.active == recorded.volume)),
                    self.volume.recovery_io_full(now_us),
                )
            },
            registrants: authority.registrants.map(Registrants::from),
            hold: Some(Hold::from(authority.hold)),
            readiness: Some(self.readiness()),
            metadata: Some(Metadata::from(&metadata)),
            load_refusal,
            load_cause,
            clock_class,
            recovery: observed
                .recovery
                .map_or(Recovery::UNAVAILABLE, |status| status.recovery(now_us)),
            phase: None,
            ended: None,
            named: recorded.named,
            roll_due: observed.roll_due,
            roll_active: observed.roll_active,
            publication_due: observed.publication_due,
            times: if self.volume.recovery_timed() {
                RecoveryTimes::of(&recovery)
            } else {
                RecoveryTimes::UNAVAILABLE
            },
            retention: self.retention(),
            suffix: self
                .volume
                .storage()
                .suffix_backlog()
                .map_or(Backlog::UNAVAILABLE, Backlog::from),
            recovery_io: RecoveryIo {
                peak: Gauge::known(io_peak, self.volume.recovery_io_limit()),
                saturated: Some(io_saturated),
            },
            attaches: recorded
                .attaches
                .map_or(Gauge::Unavailable, |live| gauge(live, MAX_ATTACHED)),
            store: observed
                .store
                .map_or(StoreOutcomes::UNAVAILABLE, StoreOutcomes::from),
            coverage: census.map_or(Coverage::UNAVAILABLE, |census| Coverage {
                saturated: gauge(census.saturated, census.pages),
                largest: gauge(census.largest, census.capacity),
            }),
            // A kept INVALIDATED holds its pair's place at the admission, so the gauge counts it beside the held pairs.
            invalidations: gauge(self.held.len(), INVALIDATIONS),
            read_defects: Some(crate::failover::report::read_defects(reads)),
            served: Some(reads.complete),
            absent_pairs: Some(crate::failover::report::absent_pairs(
                self.volume.absent_counts(),
            )),
            missed: Some(self.serve.report().errors_of(Status::Missing)),
            evicted: Some(self.volume.storage().maintain_totals().evicted),
            reports_late: Some(u32::try_from(late).unwrap_or(u32::MAX)),
            read_errors: Some(crate::failover::report::command_errors(reads.read_errors)),
            write_errors: Some(crate::failover::report::command_errors(reads.write_errors)),
            read_failed: Some(crate::failover::report::wide_count(reads.read_errors)),
            write_failed: Some(crate::failover::report::wide_count(reads.write_errors)),
            holds_refused: (self.volume.storage().pool_report())
                .map(|pool| crate::failover::report::wide_count(pool.holds_refused)),
            holdings: (self.volume.storage().domain_report())
                .map_or(Holdings::UNAVAILABLE, |domain| Holdings::of(&domain)),
            connect_us: observed.recovery.and_then(|status| status.connect_us()),
            put_refusals: PutRefusals::of(&puts),
            fills_waiting: Some(puts.run_waiters.saturating_add(puts.record_waiters)),
            store_silent: observed
                .store_silent
                .map(crate::failover::report::wide_count),
            exceeded: device.statistics.as_ref().map(Exceeded::of),
            grown_bytes: device.notes.grown.map(|grown| grown.now),
            unanswered: observed.unanswered,
            get_refusals: GetRefusals::of(&self.serve.report(), &self.parked.report()),
        })
    }

    /// Makes the volume's recovery I/O share refuse a charge in the window open at `now_us`.
    #[cfg(test)]
    pub(crate) fn refuse_recovery_io(&mut self, now_us: u64) {
        self.volume.refuse_recovery_io(now_us);
    }

    /// Applies `event` to the serving machine and observes the authority at `now_us`. The first observed withdrawal cause ends every session and withholds readiness before this returns; the pool gate takes one nonblocking attempt here and stays owed to a later observation while another holder keeps it.
    ///
    /// [`Volume::authority_event`] rejects every [`Event::OwnHolder`](crate::failover::serving::Event::OwnHolder) with [`Rejection::Unsupported`](crate::failover::serving::Rejection::Unsupported) because a Report-basis window requires a Report the volume submitted and judged.
    pub fn authority_event(
        &mut self,
        event: crate::failover::serving::Event,
        now_us: u64,
    ) -> crate::failover::serving::Outcome {
        let outcome = self.volume.authority_event(event);
        self.observe_authority(now_us);
        outcome
    }

    pub(crate) fn authority_renewal(
        &mut self,
        naming: crate::storage::store::Naming,
        now_us: u64,
    ) -> crate::failover::serving::Outcome {
        let outcome = self.volume.authority_renewal(naming);
        self.observe_authority(now_us);
        outcome
    }

    /// Unwinding skips the turn's normal completion, so [`observe_unwind`](Self::observe_unwind) calls this
    /// before the next gap reads `last_turn`.
    fn end_turn_sources(&mut self) {
        let (now, start) = (self.turn_sources(), self.turn_start);
        self.last_turn = TurnSources {
            received: now.received - start.received,
            sent: now.sent - start.sent,
            published: now.published - start.published,
        };
    }

    /// The counters a turn's sources move, as they stand.
    fn turn_sources(&self) -> TurnSources {
        TurnSources {
            received: self.report.received,
            sent: self.report.sent,
            published: self.put.report().published,
        }
    }

    /// The gap from the previous turn's start to `now_us` lands in its bucket, and the longest gap keeps that turn's sources. Gaps start at the second turn; the first gap sets the maximum even at zero, and a tie keeps the earlier maximum.
    fn observe_gap(&mut self, now_us: u64) {
        if let Some(last) = self.last_poll_us {
            let gap = now_us.saturating_sub(last);
            let bucket = (gap.max(1).ilog2() as usize).min(POLL_GAP_BUCKETS - 1);
            self.report.poll_gaps[bucket] += 1;
            // A repeat hit rules out the first gap with a single counter check.
            let first = self.report.poll_gaps[bucket] == 1
                && self.report.poll_gaps.iter().sum::<u64>() == 1;
            if first || gap > self.report.poll_gap_max_us {
                self.report.poll_gap_max_us = gap;
                self.report.poll_gap_max_after = self.last_turn;
            }
        }
        self.last_poll_us = Some(now_us);
    }

    /// A turn that unwound left `armed` set and its state may be half applied, so admission ends; the receive leases the turn left unhandled return to their pool, those of datagrams put off to a later look or turn counted as declined, and the lookahead empties, while admitted reads, requests and device references keep their custody.
    #[inline]
    fn observe_unwind(&mut self) {
        if self.armed {
            self.end_unwound();
        }
    }

    /// Out-of-line ending keeps the hot path in [`observe_unwind`](Self::observe_unwind) small.
    #[cold]
    #[inline(never)]
    fn end_unwound(&mut self) {
        self.end_turn_sources();
        self.poisoned = true;
        // A visit the unwound pass settled may not have reached its entry.
        self.parked.owe_all();
        let put_off = self.scratch[..self.deferred].iter().flatten().count();
        self.drop_as(DropReason::Declined, put_off as u64);
        self.scratch.iter_mut().for_each(|lease| *lease = None);
        (self.deferred, self.set_aside) = (0, 0);
        self.preparation.reset();
    }

    /// Whether a turn unwound, which ends admission while every read keeps its custody.
    /// An unwind during the volume-loss check in [`Owner::drain`] or [`Owner::resume`] poisons the owner.
    pub fn poisoned(&self) -> bool {
        self.poisoned || self.armed
    }

    /// Whether this attach lost its device ([`Volume::is_lost`]).
    pub fn lost(&self) -> bool {
        self.volume.is_lost()
    }

    /// Whether the owner's own receive returned its transport closed ([`DatagramError::Closed`]), as the burst
    /// logic returns it for a link that is down or lost. The receive's arm of a closed transport is the flag's
    /// one write, and the flag stays set for the rest of the attach: a receive that reports a failure sets none.
    /// An owner whose admission is closed makes no receive, so a transport that closes behind [`Owner::close`]
    /// sets none either. The flag changes no admission; the tenure's exit alone reads it
    /// (`host::serve::ended`).
    pub fn transport_closed(&self) -> bool {
        self.transport_closed
    }

    pub(crate) fn observe_loss(&mut self) -> bool {
        self.volume.observe_loss_between_ticks()
    }

    /// `volume_lost` reads the volume's loss with the owner armed, so a read that unwinds poisons the owner.
    fn volume_lost(&mut self) -> bool {
        let armed = std::mem::replace(&mut self.armed, true);
        let lost = self.volume.is_lost();
        self.armed = armed;
        lost
    }

    pub(crate) fn loss_word(&self) -> Option<crate::storage::LossWord> {
        self.volume.loss_word()
    }

    /// The commands the volume's device owes an answer, by token in slot order, and whether the turn's tick proved
    /// the device's completion queue empty; see [`Volume::owed`](crate::storage::Volume::owed) and
    /// [`Volume::queue_empty`](crate::storage::Volume::queue_empty). The serving duties age the tokens at their
    /// status turn. A turn that ended behind a recovery of the transport ran no tick and proves nothing: the
    /// volume's bit is then an earlier turn's.
    pub(crate) fn owed_commands(
        &self,
    ) -> (
        impl ExactSizeIterator<Item = Option<crate::storage::CommandToken>> + '_,
        bool,
    ) {
        let ticked = !self.ended_behind_recovery;
        (self.volume.owed(), ticked && self.volume.queue_empty())
    }

    pub(crate) fn closing(&self) -> bool {
        self.admission == Admission::Closed || self.volume.is_closed()
    }

    /// The serving machine's state, read without a clock sample.
    pub fn authority_state(&self) -> crate::failover::serving::State {
        self.volume.authority_state()
    }

    pub(crate) fn window_basis(&self) -> Option<crate::storage::Basis> {
        self.volume.window_basis()
    }

    pub(crate) fn report_period(&self) -> u64 {
        self.volume.report_period()
    }

    /// `serving_now` samples the volume's serving clock for deadline checks, observes the authority at turn time
    /// `now_us`, and returns the sample.
    pub(crate) fn serving_now(&mut self, now_us: u64) -> u64 {
        let now = self.volume.serving_now();
        self.observe_authority(now_us);
        now
    }

    pub(crate) fn record_window_open(&mut self, now_us: u64) -> bool {
        let open = self.volume.record_window_open();
        self.observe_authority(now_us);
        open
    }

    /// The Report window's start, its end and its last close, read without a clock sample.
    pub(crate) fn serving_window(&self) -> (Option<u64>, Option<u64>, Option<u64>) {
        self.volume.serving_window()
    }

    /// The Reports the volume's authority sent, saw end and gave up at their deadline.
    #[cfg(any(test, feature = "measure"))]
    pub(crate) fn authority_report_counts(&self) -> crate::storage::ReportCounts {
        self.volume.authority_report_counts()
    }

    /// The refusal the authority recorded, which its report states in the place of the read gate's denial; read
    /// without a clock sample.
    pub(crate) fn authority_refusal(&self) -> Option<crate::storage::AuthorityRefusal> {
        self.volume.authority_refusal()
    }

    /// Whether a withdrawal cause named a later tenure of the shard (`Machine::has_successor`), in any state and
    /// after any first withdrawal cause: a later shard record, a store write refused for a later tenure, or a
    /// coverage page fenced by a later activated session.
    pub fn has_successor(&self) -> bool {
        self.volume.has_successor()
    }

    pub fn authority_withdrawal(&self) -> Option<crate::failover::serving::Cause> {
        self.volume.authority_withdrawal()
    }

    /// [`Volume::lapse_verified`](crate::storage::Volume::lapse_verified) of the owner's volume.
    pub fn lapse_verified(&self) -> bool {
        self.volume.lapse_verified()
    }

    pub fn authority_flip(&self) -> Option<crate::failover::retire::Target> {
        self.volume.authority_flip()
    }

    fn mutation_open(&mut self) -> Result<(), Status> {
        if self.volume.is_lost() {
            self.admission.lose();
        }
        match self.admission {
            Admission::Closed => Err(Status::Closed),
            Admission::Lost | Admission::Draining(DrainStage::Mutations) => {
                Err(Status::OwnerUnavailable)
            }
            Admission::Open | Admission::Draining(DrainStage::Fills) if self.poisoned => {
                Err(Status::OwnerUnavailable)
            }
            Admission::Open | Admission::Draining(DrainStage::Fills) => Ok(()),
        }
    }

    fn fill_open(&mut self) -> Result<(), Status> {
        self.mutation_open()?;
        #[cfg(test)]
        if super::owner_drain_tests::planted(super::owner_drain_tests::Plant::FillsAdmitted) {
            return Ok(());
        }
        match self.draining() {
            Some(_) => Err(Status::OwnerUnavailable),
            None => Ok(()),
        }
    }

    fn quiesced(&self) -> bool {
        matches!(
            self.quiesce,
            Some(crate::storage::QuiesceProgress::Quiesced(_))
        )
    }

    /// Each turn permits at most one storage maintenance call. Its budget is `maintain_work` steps; under `maintain_by_marks` it is the storage's minimum while the last call that read the domain left the volume with room ([`OwnerConfig::need`]) and no PUT waits for room, so a volume with room pays the least for a call and one in need the most. When the call finds no more work, the owner waits [`MAINTAIN_REST_US`] microseconds before the next call. `DrainStage::Mutations` pauses expiry and headroom eviction to preserve membership until a successful [`Owner::resume`], a volume loss or [`Owner::close`]; a withdrawal keeps the pause. The pause also covers fill service, certification and slot service.
    ///
    /// During a rest with deadline `u64::MAX`, the owner checks [`Storage::maintain_due`](crate::storage::Storage::maintain_due). On `Settled { more_work: true }`, the rest continues; on `Settled { more_work: false }`, the owner starts a rest of [`MAINTAIN_REST_US`] microseconds.
    ///
    /// While [`Volume::returning`](crate::storage::Volume::returning) is set, the owner calls [`Volume::return_left`](crate::storage::Volume::return_left) once per turn when `maintain_work` is zero or `DrainStage::Mutations` is active. Otherwise, the owner makes that call after [`Self::maintenance_waits`] returns false and before checking the rest deadline.
    fn maintain(&mut self, now_us: u64) {
        #[cfg(test)]
        {
            self.maintain_spent = (0, false);
        }
        let paused =
            self.config.maintain_work == 0 || self.draining() == Some(DrainStage::Mutations);
        if !paused && self.maintenance_waits(now_us) {
            return;
        }
        if self.volume.returning() {
            self.volume.return_left();
        }
        if paused {
            return;
        }
        if let Some(until) = self.maintain_rest_until_us {
            if now_us < until {
                if until != u64::MAX {
                    return;
                }
                if self.look_waits(now_us) {
                    return;
                }
                match self.volume.storage().maintain_due() {
                    MaintainDue::Settled { more_work: true } => return,
                    MaintainDue::Settled { more_work: false } => {
                        self.maintain_rest_until_us = Some(now_us.saturating_add(MAINTAIN_REST_US));
                        return;
                    }
                    MaintainDue::Now => {}
                }
            }
            self.maintain_rest_until_us = None;
        }
        let pressed = self.maintain_pressed || self.put.waits_for_run();
        let steps = self.config.maintain_steps(self.maintain_least, pressed);
        #[cfg(test)]
        {
            let over = u64::from(steps > self.maintain_least);
            self.maintain_funded = (steps, self.maintain_funded.1 + over);
        }
        let mut work = WorkBudget::new(steps);
        let waiting = self.waits_for_runs();
        let refused = self.put.take_refused_run();
        self.volume.storage().await_runs(waiting, refused, now_us);
        self.volume.names_runs();
        let maintained = self.volume.storage().maintain(&mut work);
        #[cfg(test)]
        {
            // The steps the call debited: the sum of the budget's per-kind counters, which equals its spend.
            let counted = work.counters();
            let stopped =
                matches!(&maintained, Ok(Maintained::Open(report)) if report.budget_exhausted);
            let steps = counted.comparisons
                + counted.coordination_attempts
                + counted.visits
                + counted.updates
                + counted.hashes;
            self.maintain_spent = (steps, stopped);
        }
        match maintained {
            Ok(maintained) => {
                self.report.maintained += 1;
                if let Maintained::Open(report) = maintained {
                    self.report.maintenance_clock_unavailable +=
                        u64::from(report.clock_unavailable);
                    self.report.maintenance_contended += report.contended as u64;
                    self.report.last_certify_stall = report.certify_stall;
                    self.maintain_owed =
                        report.more_work || report.domain.is_some_and(|domain| domain.short());
                    if let Some(domain) = report.domain {
                        self.put.maintained();
                        self.maintain_room = self.room(&domain);
                        let free = domain.free_units + domain.in_flight_units;
                        self.units_short =
                            (domain.low_units + domain.escrow_units).saturating_sub(free);
                    }
                    if let Some(need) = OwnerConfig::need(&report) {
                        self.maintain_pressed = need;
                    }
                    // This call served an upload that ended unpublished ahead of it.
                    self.put.take_unpublished();
                    self.maintain_full = self.maintain_room == 0
                        && !self.maintain_pressed
                        && report.lets_turns_pass()
                        && report
                            .domain
                            .is_some_and(|domain| self.takes_a_pass(&domain));
                    if report.headroom.ran {
                        self.put.window_rests(report.window_resting);
                    }
                    if !report.more_work {
                        self.maintain_rest_until_us = Some(now_us.saturating_add(MAINTAIN_REST_US));
                    } else if self.volume.storage().maintain_due() != MaintainDue::Now {
                        self.rest_for_a_watermark(now_us);
                    }
                }
            }
            Err(error) => {
                (self.maintain_owed, self.maintain_full) = (true, false);
                self.report.maintenance_refused += 1;
                self.report.last_maintenance_refusal = Some(error);
            }
        }
    }

    /// `room` expresses slot, low-unit, claimable-unit, and retired-allowance headroom in whole fills. Each fill costs one slot and one record against each unit limit, and a domain short of its marks has none.
    fn room(&self, domain: &crate::storage::DomainReport) -> u64 {
        if domain.short() {
            return 0;
        }
        let terms = self.volume.storage().floor_terms();
        let record = terms.map_or(u64::MAX, |terms| terms.record_units.max(1));
        let retired = domain.retired_limit.saturating_sub(domain.retired_units);
        let slots = domain.free_slots + domain.filling_slots + domain.in_flight;
        let above_mark = slots.saturating_sub(domain.min_free_slots);
        let free = domain.placeable_units.min(domain.free_units) + domain.in_flight_units;
        let above_low = free.saturating_sub(domain.escrow_units + domain.low_units);
        (domain.free_slots.min(above_mark) as u64)
            .min(above_low / record)
            .min(domain.claimable_units / record)
            .min(retired / record)
    }

    /// Starts the rest that ends when a watermark moves. The caller read the storage's watermarks in this turn, so the next read is due [`MAINTAIN_LOOK_US`] microseconds of turn time from `now_us`.
    pub(super) fn rest_for_a_watermark(&mut self, now_us: u64) {
        self.maintain_rest_until_us = Some(u64::MAX);
        (self.maintain_looked_us, self.maintain_look_passed) = (now_us, 0);
    }

    /// Whether this turn passes the watermark read of a rest that waits for a watermark: fewer than [`MAINTAIN_LOOK_US`] microseconds of turn time since the last read, for at most [`MAINTAIN_LOOK_TURNS`] consecutive turns.
    fn look_waits(&mut self, now_us: u64) -> bool {
        let waits = self.maintain_look_passed < MAINTAIN_LOOK_TURNS
            && now_us.saturating_sub(self.maintain_looked_us) < MAINTAIN_LOOK_US;
        if waits {
            self.maintain_look_passed += 1;
        } else {
            self.maintain_look_passed = 0;
            self.maintain_looked_us = now_us;
        }
        waits
    }

    /// Whether the turn took a fragment of a body whose other fragments may stand behind it, on an owner whose bodies a thread checks. An owner with no such thread checks each body in the turn that would take its verdict, and the device behind it answers later than its turns. Its free units stay within one fill of their mark.
    fn leaves_for_fragments(&self) -> bool {
        self.turn_fragment && self.checks.threads() > 0
    }

    /// Whether a turn that took a fragment leaves the checking threads' verdicts to a later one, at most [`MAINTAIN_PASS_TURNS`] in a row, so the fragments behind it meet a look sooner. The publication of an upload waits for its last write as well as for its last verdict, so a write of that many turns or more hides the wait. Each turn takes them while the write of a copied fragment waits for one.
    fn verdicts_wait(&mut self) -> bool {
        let waits = self.leaves_for_fragments()
            && self.verdicts_passed < MAINTAIN_PASS_TURNS
            && self.copied_out == 0;
        self.verdicts_passed = if waits { self.verdicts_passed + 1 } else { 0 };
        waits
    }

    fn body_unsent(&mut self) -> Option<u64> {
        self.put.body_unsent(&self.requests, &self.volume)
    }

    fn maintenance_waits(&mut self, now_us: u64) -> bool {
        // A turn that took nothing over a volume that is not full, beside no longer body, asks no further term.
        let took = self.turn_ended || self.turn_begun || self.turn_fragment;
        let waits = (took || self.maintain_full || self.put.follows_body())
            && self.passes_maintenance(now_us);
        if waits {
            self.maintain_passed += 1;
        } else {
            (self.maintain_passed, self.maintain_prepares) = (0, 0);
            self.maintained_us = now_us;
        }
        waits
    }

    fn passes_maintenance(&mut self, now_us: u64) -> bool {
        let unpublished = self.put.take_unpublished();
        self.maintain_full &= !unpublished && self.admission == Admission::Open;
        let since_us = now_us.saturating_sub(self.maintained_us);
        let recent = since_us < MAINTAIN_PASS_US;
        let ends = (self.turn_ended || self.turn_begun)
            && !self.maintain_owed
            && self.maintain_room > u64::from(self.put.live())
            && recent;
        // A fragment passes a call that is owed as well: a full volume owes one in nearly every turn.
        let behind = self.units_short.saturating_add(self.put.taken_units());
        let few_claims =
            behind <= self.largest_units && self.maintain_prepares < MAINTAIN_PASS_PREPARES;
        let fragment = self.leaves_for_fragments() && few_claims;
        let in_time = since_us < MAINTAIN_BODY_US;
        // When `self.put.follows_body()` is true, a fragment defers the stage only while `in_time` holds.
        let few = (ends || fragment)
            && self.maintain_passed < MAINTAIN_PASS_TURNS
            && (in_time || !self.put.follows_body());
        let body = self.checks.threads() > 0
            && few_claims
            && in_time
            && (self.body_unsent())
                .is_some_and(|ready_us| now_us.saturating_sub(ready_us) < MAINTAIN_BODY_US);
        let passes = few || body || (self.full_passes() && recent);
        passes && !self.run_wait_woke && !self.put.waits_for_run()
    }

    /// Whether the volume of `domain` holds free what its uploads can claim before the next maintenance call, and as much of the retired allowance (`FloorTerms::claimed_in_passes`). A slot mark as small as its floor does not.
    fn takes_a_pass(&self, domain: &crate::storage::DomainReport) -> bool {
        let put = &self.config.put;
        let small = put.small_puts.min(put.puts);
        let claimed = (self.volume.storage().floor_terms()).and_then(|terms| {
            terms.claimed_in_passes(put.puts - small, small, MAINTAIN_PASS_PREPARES)
        });
        let retired = domain.retired_limit.saturating_sub(domain.retired_units);
        claimed.is_some_and(|(slots, units)| {
            domain.free_slots as u64 >= slots && domain.claimable_units.min(retired) >= units
        })
    }

    /// Whether a full volume lets this turn pass: it has no room above its marks ([`Self::room`]) and stands above their line ([`OwnerConfig::need`]), its last call left it nothing else to work for ([`MaintainReport::lets_turns_pass`](crate::storage::MaintainReport::lets_turns_pass)), and fewer than [`MAINTAIN_PASS_PREPARES`] PREPAREs came behind that call. The marks hold the volume's room meanwhile.
    ///
    /// The next look is [`maintenance_waits`](Self::maintenance_waits) itself, which every turn makes: the turn of the last of those PREPAREs calls, and so does the first turn [`MAINTAIN_PASS_US`] past the last call, unless a longer body defers it ([`MAINTAIN_BODY_US`], or [`MAINTAIN_PASS_TURNS`] turns that each took a fragment). An INVALIDATE, a local publication, a parked GET that left its fill, an upload that ended unpublished, a drain, a withdrawal and a reopened admission each end the passes in their own turn.
    fn full_passes(&self) -> bool {
        self.maintain_full && self.maintain_prepares < MAINTAIN_PASS_PREPARES
    }

    /// Ends the maintenance stage's rest and the passes of a full volume, so that this turn's stage makes its call.
    fn call_for_maintenance(&mut self) {
        self.maintain_rest_until_us = None;
        self.maintain_full = false;
    }

    fn receive_batch(&mut self, now_us: u64) {
        let end = self.receive_behind_deferred();
        self.deferred = 0;
        let (served, mut hit_waits) = (self.report.get_frames, None);
        if self.turn_ended && self.serve.put_results_queued() && !self.gets_wait(end) {
            self.answer_ended(now_us);
        }
        if end == 0 {
            return;
        }
        self.short_bodies_first(end);
        // The ordinals of the frames of the window being handled; its keys lead `window`.
        let mut run = 0..0;
        // The ordinal of the next frame: one per lone datagram and one per frame of a packed datagram.
        let mut ordinal = 0;
        // The tag of the datagram after the one being handled, when `pair_bare` tagged the two in one computation.
        let mut ahead: Option<[u8; TAG_LEN]> = None;
        let mut group: [Option<(PacketLease<'m>, Received)>; DATA_GROUP] = [None, None, None, None];
        let mut count = 0;
        let mut from = 0;
        for at in 0..end {
            if at < from {
                continue;
            }
            let here = ordinal;
            let meta = self.meta[at];
            let data = self.scratch[at].as_ref().map(PacketLease::bytes);
            if let Some(bytes) = data.filter(|bytes| is_put_data(bytes)) {
                let aside = is_long(bytes)
                    && *hit_waits.get_or_insert_with(|| {
                        self.report.get_frames != served || self.gets_wait(end)
                    });
                // A run is taken only where no fragment of the turn stands aside, so `take_aged` sees each later one.
                if !aside && self.set_aside == 0 && count == 0 && at + DATA_GROUP <= end {
                    let taken = self.take_run(at, now_us);
                    if taken > 0 {
                        from = at + taken;
                        ordinal += taken;
                        continue;
                    }
                }
                let Some(lease) = self.scratch[at].take() else {
                    continue;
                };
                ordinal += 1;
                if aside {
                    self.scratch[self.deferred] = Some(lease);
                    self.meta[self.deferred] = meta;
                    self.deferred += 1;
                    self.set_aside += 1;
                    continue;
                }
                if self.set_aside > 0 {
                    self.take_aged(&mut group, &mut count, lease.bytes(), meta, now_us);
                }
                group[count] = Some((lease, meta));
                count += 1;
                if count == DATA_GROUP {
                    self.take_group(&mut group, now_us);
                    count = 0;
                }
                continue;
            }
            let packed = packed_gets(self.scratch[at].as_ref(), meta);
            ordinal += packed.map_or(1, |(frames, _)| frames);
            let mut early_tag = ahead.take();
            // A packed datagram's frames are handled one by one, each to its end before the next, through the GET
            // path a lone datagram of the same bytes takes; a refused frame counts under its reason alone.
            if let Some((_, peer)) = packed {
                // A tag settled ahead belongs to the later frame of a bare pair, an ACK or a PUT control frame,
                // and a packed datagram's first kind byte says GET.
                debug_assert!(early_tag.is_none());
                let lease = self.scratch[at]
                    .take()
                    .expect("a packed datagram is leased");
                self.tally(Ok(()));
                let served = self.report.get_frames;
                let (frames, _) = lease.bytes().as_chunks::<HEADER_LEN>();
                // The frame a window scan parsed each of this datagram's chunks to; that frame's handling reads it
                // in place of a second parse.
                let mut scanned = [None; MAX_PACKED_GETS];
                for (frame, bytes) in frames.iter().enumerate() {
                    let ordinal = here + frame;
                    if ordinal >= run.end {
                        let own = Own {
                            frames: &frames[frame..],
                            received: meta,
                            scanned: &mut scanned[frame..],
                        };
                        run = self.prepare_window(ordinal, own, at + 1, end);
                    }
                    self.take_aged(&mut group, &mut count, bytes, meta, now_us);
                    let entry = run
                        .contains(&ordinal)
                        .then(|| self.window_entry(&run, ordinal));
                    let (prepared, tag) = entry.as_ref().map(|(p, t)| (p, *t)).unzip();
                    let outcome = match scanned[frame] {
                        Some(frame) => self.take_frame(&frame, peer, prepared, tag, now_us),
                        None => self.accept(bytes, meta, prepared, tag, now_us),
                    };
                    if let Err(reason) = outcome {
                        self.report.packed_dropped_by[reason as usize] += 1;
                    }
                }
                self.report.get_datagrams += u64::from(self.report.get_frames != served);
                continue;
            }
            if here >= run.end {
                // A window requires at least two frames.
                run = if self.window.len() < 2
                    || at + 1 >= end
                    || get_candidate(&self.scratch[at], meta).is_none()
                {
                    debug_assert!(
                        self.window.len() < 2
                            || window_frames(&self.scratch, &self.meta, at, end)
                                .nth(1)
                                .is_none(),
                        "a scan from the batch's last slot, or from a datagram that holds no GET, ends before a second frame"
                    );
                    here..here
                } else {
                    let own = Own {
                        frames: &[],
                        received: meta,
                        scanned: &mut [],
                    };
                    self.prepare_window(here, own, at, end)
                };
            }
            if early_tag.is_none()
                && !run.contains(&here)
                && at + 1 < end
                && let Some(tags) = self.pair_bare(at)
            {
                early_tag = Some(tags[0]);
                ahead = Some(tags[1]);
                #[cfg(test)]
                PAIRED_BARE.with(|count| count.set(count.get() + 2));
            }
            let Some(lease) = self.scratch[at].take() else {
                self.drop_as(DropReason::Vacant, 1);
                continue;
            };
            self.take_aged(&mut group, &mut count, lease.bytes(), meta, now_us);
            let entry = run.contains(&here).then(|| self.window_entry(&run, here));
            let (prepared, tag) = match &entry {
                Some((prepared, tag)) => {
                    // A window holds GET frames alone, and a tag settled ahead belongs to an ACK or a PUT
                    // control frame.
                    debug_assert!(early_tag.is_none());
                    (Some(prepared), Some(*tag))
                }
                None => (None, early_tag),
            };
            let served = self.report.get_frames;
            self.turn_begun |= is_put_begin(lease.bytes());
            if is_put_prepare(lease.bytes()) {
                self.maintain_room = self.maintain_room.saturating_sub(1);
                self.maintain_prepares = self.maintain_prepares.saturating_add(1);
            }
            let outcome = self.accept(lease.bytes(), meta, prepared, tag, now_us);
            self.tally(outcome);
            self.report.get_datagrams += u64::from(self.report.get_frames != served);
        }
        if count > 0 {
            self.take_group(&mut group, now_us);
        }
        self.end_takes(now_us);
    }

    /// The lookup context and window tag of the frame at `ordinal`, which the window `run` holds. A window frame
    /// takes its entry and derives the lookahead `DEPTH` frames on before it is handled, so the routes ahead are in
    /// flight across its handling; its lookup uses the entry only for its authenticated key.
    fn window_entry(
        &mut self,
        run: &std::ops::Range<usize>,
        ordinal: usize,
    ) -> (PreparedLookup<'s, P>, [u8; TAG_LEN]) {
        assert!(
            run.contains(&ordinal),
            "frame {ordinal} lies outside the window {run:?}"
        );
        let key = self.window[ordinal - run.start];
        let prepared = self.preparation.take(ordinal, &key);
        self.preparation.advance(&self.window[..run.len()], ordinal);
        (prepared, self.tags[ordinal - run.start])
    }

    /// The tags of the datagrams at `at` and `at + 1` from one computation of two chains, when both are [`bare_candidate`]s whose principal and key epoch the ring admits: ACK, PUT BEGIN, PUT PREPARE and PUT CANCEL tags cover the header and an empty body, so they are computed before the frames parse. `None` delegates tag computation to each frame's processing.
    fn pair_bare(&self, at: usize) -> Option<[[u8; TAG_LEN]; 2]> {
        let input = |slot: usize| {
            let lease = bare_candidate(&self.scratch[slot], self.meta[slot])?;
            let header = lease.bytes().first_chunk()?;
            tag_input(
                &self.ring,
                self.config.endpoint,
                header,
                self.meta[slot].peer?,
            )
        };
        let (first, peer_a) = input(at)?;
        let (second, peer_b) = input(at + 1)?;
        self.ring.tag_pair([peer_a, peer_b], [&first, &second])
    }

    /// Prepares the window of eligible GET frames that starts at the frame
    /// of ordinal `first`, as the module documentation states, and returns
    /// the ordinals of its frames: empty for a run shorter than two. The
    /// scan walks the frames of `own`, then the datagrams in receive slots
    /// `next..end`; `own` is empty when the frame at `first` is the lone
    /// datagram in slot `next`. When the scan parses the run's first GET, the
    /// lookahead empties before that key replaces the window's earlier keys.
    fn prepare_window(
        &mut self,
        first: usize,
        own: Own<'_, '_>,
        next: usize,
        end: usize,
    ) -> std::ops::Range<usize> {
        let empty = first..first;
        let crc = self.crc;
        let later = || window_frames(&self.scratch, &self.meta, next, end);
        // A run reaches two only when the capacity is at least two and a
        // frame that may extend the run follows the one at `first`; otherwise
        // that frame is handled alone, without the scan's parse.
        if self.window.len() < 2
            || (own.frames.len() < 2 && later().nth(1 - own.frames.len()).is_none())
        {
            return empty;
        }
        // A frame that parses as a GET joins the run; its key follows the
        // run's earlier keys.
        let capacity = self.window.len();
        let mut width = 0;
        let mut join = |frame: &Frame<'_>| {
            let get = frame.header().kind == Kind::Get;
            if get {
                if width == 0 {
                    self.preparation.reset();
                }
                self.window[width] = frame.header().key;
                width += 1;
            }
            get
        };
        // The datagram's own frames come first, and each that parses stays
        // in `own.scanned` for its handling; the first frame that fails ends
        // the run.
        let mut whole = true;
        for (bytes, scanned) in own.frames.iter().zip(own.scanned).take(capacity) {
            whole = match parse(crc, bytes, own.received.truncated) {
                Ok(frame) => {
                    *scanned = Some(frame);
                    join(&frame)
                }
                Err(_) => false,
            };
            if !whole {
                break;
            }
        }
        if whole {
            for (bytes, received) in later().take(capacity.saturating_sub(own.frames.len())) {
                if !parse(crc, bytes, received.truncated).is_ok_and(|frame| join(&frame)) {
                    break;
                }
            }
        }
        if width < 2 {
            return empty;
        }
        // The routes and summary hints go out first and the staging follows
        // the tags, so the summaries arrive during the hashing and the staged
        // reads hit; the head positions, looked up right after, are hinted
        // blind.
        self.preparation.derive_ahead(&self.window[..width], first);
        self.preparation.hint_head();
        let (endpoint, ring) = (self.config.endpoint, &self.ring);
        let alone =
            |tags: &mut [[u8; TAG_LEN]], position: usize, input: Option<(MacInput<'_>, PeerId)>| {
                if let Some((input, peer)) = input
                    && let Some(tag) = ring.tag(peer, &input)
                {
                    tags[position] = tag;
                    #[cfg(test)]
                    WINDOW_TAGS.with(|count| count.set(count.get() + 1));
                }
            };
        // The window's frames, walked again in the scan's order, each with its tag input.
        let mut inputs = own
            .frames
            .iter()
            .map(|bytes| (bytes.as_slice(), own.received))
            .chain(later())
            .take(width)
            .map(|(bytes, received)| {
                tag_input(ring, endpoint, bytes.first_chunk()?, received.peer?)
            });
        let pair = |tags: &mut [[u8; TAG_LEN]],
                    position: usize,
                    first: Option<(MacInput<'_>, PeerId)>,
                    second: Option<(MacInput<'_>, PeerId)>| {
            let paired = match (&first, &second) {
                (Some((first, peer_a)), Some((second, peer_b))) => {
                    ring.tag_pair([*peer_a, *peer_b], [first, second])
                }
                _ => None,
            };
            match paired {
                Some(two) => {
                    tags[position] = two[0];
                    tags[position + 1] = two[1];
                    #[cfg(test)]
                    WINDOW_TAGS.with(|count| count.set(count.get() + 2));
                }
                None => {
                    alone(tags, position, first);
                    alone(tags, position + 1, second);
                }
            }
        };
        let mut position = 0;
        // Four frames' chains hash together while four remain, then the last three, two or one.
        while position + 3 < width {
            let four: [_; 4] = std::array::from_fn(|_| inputs.next().flatten());
            let grouped = match &four {
                [
                    Some((a, peer_a)),
                    Some((b, peer_b)),
                    Some((c, peer_c)),
                    Some((d, peer_d)),
                ] => ring.tag_group([(*peer_a, a), (*peer_b, b), (*peer_c, c), (*peer_d, d)]),
                _ => None,
            };
            match grouped {
                Some(tags) => {
                    self.tags[position..position + 4].copy_from_slice(&tags);
                    #[cfg(test)]
                    WINDOW_TAGS.with(|count| count.set(count.get() + 4));
                }
                None => {
                    let [first, second, third, fourth] = four;
                    pair(&mut self.tags, position, first, second);
                    pair(&mut self.tags, position + 2, third, fourth);
                }
            }
            position += 4;
        }
        if position + 2 < width {
            let three: [_; 3] = std::array::from_fn(|_| inputs.next().flatten());
            let grouped = match &three {
                [Some((a, peer_a)), Some((b, peer_b)), Some((c, peer_c))] => {
                    ring.tag_group([(*peer_a, a), (*peer_b, b), (*peer_c, c)])
                }
                _ => None,
            };
            match grouped {
                Some(tags) => {
                    self.tags[position..position + 3].copy_from_slice(&tags);
                    #[cfg(test)]
                    WINDOW_TAGS.with(|count| count.set(count.get() + 3));
                }
                None => {
                    let [first, second, third] = three;
                    pair(&mut self.tags, position, first, second);
                    alone(&mut self.tags, position + 2, third);
                }
            }
        } else if position + 1 < width {
            let (first, second) = (inputs.next().flatten(), inputs.next().flatten());
            pair(&mut self.tags, position, first, second);
        } else if position < width {
            alone(&mut self.tags, position, inputs.next().flatten());
        }
        self.preparation.stage_first();
        #[cfg(test)]
        {
            self.windows.prepared += 1;
            self.windows.gets += width as u64;
        }
        first..first + width
    }

    fn take_group(
        &mut self,
        group: &mut [Option<(PacketLease<'m>, Received)>; DATA_GROUP],
        now_us: u64,
    ) {
        // The lone-fragment branch limits each `accept_data` pass to one array slot.
        match group {
            [lone @ Some(_), None, None, None] => {
                let outcomes = self.accept_data(&mut [lone.take()], now_us);
                self.took_group(outcomes, now_us);
            }
            group => {
                let outcomes = self.accept_data(group, now_us);
                self.took_group(outcomes, now_us);
            }
        }
    }

    fn took_group<const N: usize>(
        &mut self,
        outcomes: [Option<Result<(), DropReason>>; N],
        now_us: u64,
    ) {
        for outcome in outcomes.into_iter().flatten() {
            self.tally(outcome);
        }
        for at in 0..N {
            let Some(table) = self.offered[at].take() else {
                continue;
            };
            if self.offered[at..].contains(&Some(table)) {
                continue;
            }
            self.offer_granted(table, now_us);
        }
    }

    fn offer_granted(&mut self, table: RequestId, now_us: u64) {
        let kept =
            (self.unoffered[..self.unoffered_len].iter()).position(|kept| *kept == Some(table));
        if self.put.holds_granted(&mut self.requests, table) {
            if let Some(kept) = kept {
                self.unoffered_len -= 1;
                self.unoffered.swap(kept, self.unoffered_len);
            }
        } else if kept.is_some() {
            return;
        } else if self.unoffered_len < HAND_OVER {
            self.unoffered[self.unoffered_len] = Some(table);
            self.unoffered_len += 1;
            return;
        }
        self.offer(table, now_us);
    }

    #[inline(never)]
    fn take_run(&mut self, at: usize, now_us: u64) -> usize {
        #[cfg(test)]
        if HELD_PLACES.with_borrow(Option::is_some) {
            return 0;
        }
        let Some(run) = self.open_run(at) else {
            return 0;
        };
        let keep = self.next_handed(now_us);
        let ahead = self.volume.may_send_ahead();
        let taken = self.put.claim_run(
            &mut self.requests,
            (self.receive, ahead),
            (run.table, run.opened.peer),
            &mut self.scratch[at..at + DATA_GROUP],
            &mut self.handing[keep..hand_over_at()],
        );
        if taken > 0 {
            self.turn_fragment |= run.count > SHORT_FRAGMENTS;
            self.hands_now |= (self.handing[keep].as_ref())
                .is_some_and(|(place, ..)| goes_at_once(*place, run.count));
            self.handed += taken;
            self.report.handled += taken as u64;
            self.report.run_fragments += taken as u64;
            self.offer_granted(run.table, now_us);
        }
        taken
    }

    #[inline(always)]
    fn open_run(&mut self, at: usize) -> Option<Opening> {
        let leases = &self.scratch[at..at + DATA_GROUP];
        let metas = &self.meta[at..at + DATA_GROUP];
        let peer = metas[0].peer?;
        if metas
            .iter()
            .any(|meta| meta.truncated || meta.peer != Some(peer))
        {
            return None;
        }
        let first = leases[0].as_ref()?.bytes();
        let known = (self.run.as_ref()).filter(|run| run.opening.opened.peer == peer);
        let known = known.and_then(|run| {
            let frame = following_put_data(self.crc, &run.header, first)?;
            Some((frame, run.opening))
        });
        let (first, opening, opens) = match known {
            Some((frame, opening)) => (frame, opening, false),
            None => {
                let second = leases[1].as_ref()?.bytes();
                if !same_upload(first.first_chunk()?, second.first_chunk()?) {
                    return None;
                }
                let first = canonical_put_data(self.crc, first, false)?;
                let header = first.header();
                let opened = self.sessions.opens(peer, &header)?;
                let table = self.put.taking(&mut self.requests, opened, &header)?;
                let count = header.count;
                let opening = Opening {
                    opened,
                    table,
                    count,
                };
                (first, opening, true)
            }
        };
        let mut frames = [first; DATA_GROUP];
        for (lease, frame) in leases.iter().zip(&mut frames).skip(1) {
            let bytes = lease.as_ref()?.bytes();
            *frame = following_put_data(self.crc, first.encoded(), bytes)?;
        }
        let pass = HeaderPass(&self.ring, self.config.endpoint);
        let verified = pass.verify(frames.each_ref().map(|frame| (frame, peer)));
        if verified.iter().any(Result::is_err) {
            return None;
        }
        if opens {
            #[cfg(test)]
            OPENED_RUNS.set(OPENED_RUNS.get() + 1);
            let header = *first.encoded();
            self.run = Some(Run { opening, header });
        }
        let asked = frames
            .iter()
            .all(|frame| self.sessions.asks(opening.opened, frame.sequence()));
        asked.then_some(opening)
    }

    fn offer(&mut self, table: RequestId, now_us: u64) {
        #[cfg(test)]
        step(Step::Offered);
        self.put.offer(
            &mut self.requests,
            &mut self.serve,
            &mut self.volume,
            self.receive,
            table,
            now_us,
        );
    }

    fn receive_behind_deferred(&mut self) -> usize {
        let kept = self.deferred;
        let received = self.transport.receive(
            self.receive,
            &mut self.scratch[kept..],
            &mut self.meta[kept..],
        );
        let got = match received {
            Ok(got) => got,
            // `DatagramError::Closed` marks the end of receiving. The tenure checks `transport_closed` on exit. `Failed` applies only to the current receive; only sends return `RecoveryDue`.
            Err(DatagramError::Closed) => {
                self.transport_closed = true;
                0
            }
            Err(DatagramError::Failed { .. } | DatagramError::RecoveryDue) => 0,
        };
        self.report.received += got as u64;
        let room = self.scratch.len() - kept;
        self.drop_as(DropReason::Vacant, (got - got.min(room)) as u64);
        kept + got.min(room)
    }

    fn look(&mut self, now_us: u64) {
        let end = self.receive_behind_deferred();
        let mut group: [Option<(PacketLease<'m>, Received)>; DATA_GROUP] = [None, None, None, None];
        let mut count = 0;
        for at in self.deferred..end {
            let meta = self.meta[at];
            let Some(lease) = self.scratch[at].take() else {
                continue;
            };
            if !is_offered_data(lease.bytes())
                || self.ages_deferred(lease.bytes(), meta)
                || self.prepare_waits(0..self.deferred, lease.bytes(), meta)
            {
                self.scratch[self.deferred] = Some(lease);
                self.meta[self.deferred] = meta;
                self.deferred += 1;
                continue;
            }
            group[count] = Some((lease, meta));
            count += 1;
            if count == DATA_GROUP {
                self.take_group(&mut group, now_us);
                count = 0;
            }
        }
        if count > 0 {
            self.take_group(&mut group, now_us);
        }
        self.end_takes(now_us);
    }

    fn short_bodies_first(&mut self, end: usize) {
        let mut front = None;
        for at in 0..end {
            let lease = self.scratch[at].as_ref();
            match (
                lease.and_then(|lease| granted_count(lease.bytes())),
                &mut front,
            ) {
                (_, None) if lease.is_some_and(|lease| is_long(lease.bytes())) => front = Some(at),
                (Some(count), Some(front))
                    if count <= SHORT_BODY
                        && !lease.is_some_and(|lease| {
                            self.prepare_waits(*front..at, lease.bytes(), self.meta[at])
                        }) =>
                {
                    self.scratch[*front..=at].rotate_right(1);
                    self.meta[*front..=at].rotate_right(1);
                    *front += 1;
                }
                _ => {}
            }
        }
    }

    fn prepare_waits(&self, waiting: std::ops::Range<usize>, bytes: &[u8], meta: Received) -> bool {
        let (leases, metas) = (&self.scratch[waiting.clone()], &self.meta[waiting]);
        leases.iter().zip(metas).any(|(lease, before)| {
            let own = |lease: &PacketLease<'_>| {
                is_put_prepare(lease.bytes()) && raw_request(lease.bytes()) == raw_request(bytes)
            };
            before.peer == meta.peer && lease.as_ref().is_some_and(own)
        })
    }

    fn ages_deferred(&self, bytes: &[u8], meta: Received) -> bool {
        let Some(later) = meta.peer.and(raw_sequence(bytes)) else {
            return false;
        };
        (0..self.deferred).any(|before| {
            self.meta[before].peer == meta.peer
                && self.scratch[before]
                    .as_ref()
                    .and_then(|pending| raw_sequence(pending.bytes()))
                    .is_some_and(|earlier| self.sessions.ages_out(earlier, later))
        })
    }

    /// A waiting upload triggers the publication pass when its write ends or it counts its last fragment.
    #[inline]
    fn publish_ended(&mut self, now_us: u64) {
        if self.put.ends_pending(&mut self.volume) {
            self.publish_ended_pass(now_us);
        }
    }

    #[inline(never)]
    fn publish_ended_pass(&mut self, now_us: u64) {
        self.put.tick(&mut self.requests, &mut self.serve, now_us);
        let (mut from, mut looks, mut published) = (0, 0, false);
        while let Some((rank, table)) = self.put.next_ended(&mut self.requests, &self.volume, from)
        {
            let looks_on = published && looks < LOOKS && self.admission != Admission::Closed;
            if looks_on {
                looks += 1;
                #[cfg(test)]
                step(Step::Looked);
                self.look(now_us);
            }
            #[cfg(test)]
            let live = self.put.report().published;
            self.put.publish_ended(
                &mut self.requests,
                &mut self.serve,
                &mut self.volume,
                self.coverage.as_ref(),
                (table, looks_on),
                now_us,
            );
            #[cfg(test)]
            if self.put.report().published != live {
                step(Step::Published);
            }
            published = true;
            self.turn_ended = true;
            self.maintain_room = self.maintain_room.saturating_sub(1);
            from = rank + 1;
        }
    }

    /// Counts one examined datagram: handled, or dropped under its reason.
    fn tally(&mut self, outcome: Result<(), DropReason>) {
        match outcome {
            Ok(()) => self.report.handled += 1,
            Err(reason) => self.drop_as(reason, 1),
        }
    }

    /// Counts `n` datagrams dropped under `reason`, moving `dropped` with the reason's counter.
    fn drop_as(&mut self, reason: DropReason, n: u64) {
        self.report.dropped += n;
        self.report.dropped_by[reason as usize] += n;
    }

    /// Takes the `count` pending fragments of `group` before the frame `bytes` is handled, when that frame would age one of them out.
    #[inline(always)]
    fn take_aged(
        &mut self,
        group: &mut [Option<(PacketLease<'m>, Received)>; DATA_GROUP],
        count: &mut usize,
        bytes: &[u8],
        meta: Received,
        now_us: u64,
    ) {
        if *count > 0 && self.ages_out(group, bytes, meta) {
            self.take_group(group, now_us);
            *count = 0;
        }
        if self.set_aside > 0 && self.ages_deferred(bytes, meta) {
            self.take_set_aside(group, count, now_us);
        }
    }

    fn take_behind_hits(&mut self, now_us: u64) {
        let mut group = [None, None, None, None];
        self.take_set_aside(&mut group, &mut 0, now_us);
        self.end_takes(now_us);
    }

    #[inline(never)]
    fn take_set_aside(
        &mut self,
        group: &mut [Option<(PacketLease<'m>, Received)>; DATA_GROUP],
        count: &mut usize,
        now_us: u64,
    ) {
        let aside = std::mem::take(&mut self.set_aside);
        let mut at = 0;
        while at < aside {
            if *count == 0 && at + DATA_GROUP <= aside {
                let taken = self.take_run(at, now_us);
                if taken > 0 {
                    at += taken;
                    continue;
                }
            }
            group[*count] = self.scratch[at].take().map(|lease| (lease, self.meta[at]));
            at += 1;
            *count += 1;
            if *count == DATA_GROUP {
                self.take_group(group, now_us);
                *count = 0;
            }
        }
        if *count > 0 {
            self.take_group(group, now_us);
            *count = 0;
        }
        self.scratch[..self.deferred].rotate_left(aside);
        self.meta[..self.deferred].rotate_left(aside);
        self.deferred -= aside;
    }

    /// The batch takes `group` before the frame `bytes` when admitting that frame first would make a pending same-peer fragment stale in that peer's replay window. The check reads the frame's own sequence, so each frame of a packed datagram meets it with its own.
    fn ages_out(
        &self,
        group: &[Option<(PacketLease<'m>, Received)>; DATA_GROUP],
        bytes: &[u8],
        meta: Received,
    ) -> bool {
        let Some(later) = meta.peer.and(raw_sequence(bytes)) else {
            return false;
        };
        group.iter().flatten().any(|(pending, received)| {
            received.peer == meta.peer
                && raw_sequence(pending.bytes())
                    .is_some_and(|earlier| self.sessions.ages_out(earlier, later))
        })
    }

    /// `accept_data` returns outcomes at the corresponding indices in `group`, with `None` for absent datagrams. Header verification precedes [`PutCore::claim_place`]; [`settle_data`](Self::settle_data) checks frame tags for claimed and resent packets. A single-fragment upload qualifies for [`PutCore::claim_lone`] only after both tags, the body CRC, and session admission pass.
    #[inline(never)]
    fn accept_data<const N: usize>(
        &mut self,
        group: &mut [Option<(PacketLease<'m>, Received)>; N],
        now_us: u64,
    ) -> [Option<Result<(), DropReason>>; N] {
        let mut opened: [Option<Result<Opened, DropReason>>; N] = [None; N];
        let mut lone: [Option<Place>; N] = [None; N];
        {
            let mut parsed: [Option<(Frame<'_>, PeerId)>; N] = [None; N];
            for (at, received) in group.iter().enumerate() {
                let Some((lease, meta)) = received else {
                    continue;
                };
                if let Some(peer) = meta.peer
                    && let Some(frame) = canonical_put_data(self.crc, lease.bytes(), meta.truncated)
                {
                    parsed[at] = Some((frame, peer));
                    continue;
                }
                match parsed_put_data(self.crc, lease, *meta) {
                    Ok(frame) => parsed[at] = Some(frame),
                    Err(reason) => opened[at] = Some(Err(reason)),
                }
            }
            let pass = HeaderPass(&self.ring, self.config.endpoint);
            for (at, verdict) in in_groups(&pass, &parsed).into_iter().enumerate() {
                if let Some(verdict) = verdict {
                    opened[at] = Some(self.open_put_data(verdict));
                }
            }
            self.pass_lone(&mut parsed, &opened, &mut lone);
        }
        let mut outcomes = [None; N];
        let mut places = [None; N];
        let mut unsettled = false;
        for (at, received) in group.iter_mut().enumerate() {
            if let Some(place) = lone[at] {
                let taken = self.put.claim_lone(&mut self.requests, place, received);
                if taken {
                    self.count_run(place.table(), now_us);
                }
                *received = None;
                outcomes[at] = Some(declined(taken));
                continue;
            }
            let (Some((lease, meta)), Some(opened)) = (&*received, opened[at]) else {
                continue;
            };
            let session = match opened {
                Err(reason) => {
                    if reason == DropReason::Version {
                        self.note_foreign(lease.bytes(), *meta, now_us);
                    }
                    outcomes[at] = Some(Err(reason));
                    *received = None;
                    continue;
                }
                Ok(session) => session,
            };
            let header = put_data_header(lease.bytes());
            let keep = self.next_handed(now_us);
            let ahead = self.volume.may_send_ahead();
            let claim = self.put.claim_place(
                &mut self.requests,
                (self.receive, ahead),
                (session, &header),
                received,
                &mut self.handing[keep],
                now_us,
            );
            self.turn_fragment |=
                header.count > SHORT_FRAGMENTS && matches!(claim, Claim::Claimed(_));
            match claim {
                Claim::Claimed(place) => {
                    self.offered[at] = Some(place.table());
                    #[cfg(test)]
                    if HELD_PLACES.with_borrow_mut(|held| {
                        held.as_mut().map(|held| held.push(place)).is_some()
                    }) {
                        self.handing[keep] = None;
                        continue;
                    }
                    if self.handing[keep].is_some() {
                        self.hands_now |= goes_at_once(place, header.count);
                        self.handed = keep + 1;
                        outcomes[at] = Some(Ok(()));
                    } else {
                        places[at] = Some(place);
                        unsettled = true;
                    }
                }
                Claim::Resent => unsettled = true,
                Claim::Dropped => {
                    outcomes[at] = Some(Err(DropReason::Declined));
                    *received = None;
                }
                Claim::Held => outcomes[at] = Some(Ok(())),
            }
        }
        if unsettled {
            let resent = std::array::from_fn(|at| group[at].take());
            self.settle_data(places, resent, &mut outcomes, now_us);
        }
        outcomes
    }

    /// Within a group, only the first candidate for a given [`Place`] reaches frame-tag verification. `pass_lone` keeps its `lone` entry only if the frame tag, body CRC, and session admission pass.
    #[inline]
    fn pass_lone<const N: usize>(
        &mut self,
        parsed: &mut [Option<(Frame<'_>, PeerId)>; N],
        opened: &[Option<Result<Opened, DropReason>>; N],
        lone: &mut [Option<Place>; N],
    ) {
        #[cfg(test)]
        if HELD_PLACES.with_borrow(Option::is_some) {
            return;
        }
        if self.volume.is_lost() {
            return;
        }
        for at in 0..N {
            let place = match (&parsed[at], opened[at]) {
                (Some((frame, _)), Some(Ok(opened))) => {
                    (self.put).lone_place(&mut self.requests, opened, &frame.header())
                }
                _ => None,
            };
            let place = place.filter(|place| !lone[..at].contains(&Some(*place)));
            lone[at] = place;
            if place.is_none() {
                parsed[at] = None;
            }
        }
        let pass = BodyPass(&self.ring, self.config.endpoint);
        for (at, verdict) in in_groups(&pass, parsed).into_iter().enumerate() {
            let passed = verdict.and_then(Result::ok).is_some_and(|frame| {
                frame.check_body(self.crc).is_ok() && self.sessions.admit_checked(&frame).is_ok()
            });
            if !passed {
                lone[at] = None;
            }
        }
    }

    /// When `handing` reaches the handover threshold, `next_handed` hands it over before returning the next free index.
    #[inline(always)]
    fn next_handed(&mut self, now_us: u64) -> usize {
        if self.handed == hand_over_at() {
            self.hand_over(now_us);
        }
        self.handed
    }

    /// Ends a loop over received datagrams. It offers the uploads whose fragments the loop took and hands the fragments in `handing` to the checking threads. With at most [`OwnerConfig::held_uploads`] uploads live, longer bodies' fragments stay until the turn has rung for its write commands, those of earlier turns among them.
    fn end_takes(&mut self, now_us: u64) {
        let stay = self.checks.threads() > 0
            && !self.hands_now
            && self.put.live() <= self.config.held_uploads;
        match stay {
            true => self.offer_unoffered(now_us),
            false => self.hand_over(now_us),
        }
    }

    fn offer_unoffered(&mut self, now_us: u64) {
        for at in 0..std::mem::take(&mut self.unoffered_len) {
            if let Some(table) = self.unoffered[at] {
                self.offer(table, now_us);
            }
        }
        self.run = None;
    }

    /// `hand_over` processes pending fragments in reverse insertion order.
    fn hand_over(&mut self, now_us: u64) {
        self.offer_unoffered(now_us);
        self.hands_now = false;
        let (key_epoch, endpoint) = (self.ring.epoch(), self.config.endpoint);
        #[cfg(test)]
        if self.handed > 0 {
            step(Step::Handed);
        }
        self.checks.hits_owe(self.volume.hit_bytes_owed());
        for at in (0..std::mem::take(&mut self.handed)).rev() {
            let Some((place, hold, peer)) = self.handing[at].take() else {
                continue;
            };
            let placed = self.put.placed(&self.requests, place);
            // The hold is the packet's body, so what the packet holds beyond it leads up to it.
            let job = placed.and_then(|(packet, _)| {
                let lead = packet.len().checked_sub(hold.bytes().len())?;
                let lead = u32::try_from(lead).ok()?;
                Job::new(place, peer, key_epoch, endpoint, lead, &hold)
            });
            if let Some(job) = job
                && self.checks.push(hold, job).is_ok()
            {
                self.copied_out += u32::from(place.copied());
                continue;
            }
            let mut outcomes = [None];
            self.settle_data([Some(place)], [None], &mut outcomes, now_us);
            if let Some(Err(reason)) = outcomes[0] {
                self.report.handled -= 1;
                self.drop_as(reason, 1);
            }
        }
        self.checks.publish();
    }

    #[inline]
    fn take_verdicts(&mut self, now_us: u64) {
        if self.checks.out() != 0 {
            self.take_verdicts_out(now_us);
        }
    }

    #[inline(never)]
    fn take_verdicts_out(&mut self, now_us: u64) {
        assert!(!self.checks.failed(), "a body checker's thread ended");
        #[cfg(test)]
        if HOLD_VERDICTS.get() {
            VERDICT_HELD.set(true);
            return;
        }
        #[cfg(test)]
        step(Step::Verdicts);
        // The verdicts of one upload come in runs, and the upload is looked at once behind each run.
        let mut run = None;
        let mut first = None;
        #[cfg(test)]
        let mut left = VERDICTS_A_TURN.get();
        while let Some(verdict) = self.checks.take() {
            self.copied_out -= u32::from(verdict.place.copied());
            let table = verdict.place.table();
            if let Some(ended) = run.take_if(|open| *open != table) {
                self.count_run(ended, now_us);
                first = None;
            }
            match self.settle_verdict(&verdict, &mut first, now_us) {
                Ok(()) => run = Some(table),
                Err(reason) => {
                    first = None;
                    self.report.handled -= 1;
                    self.drop_as(reason, 1);
                }
            }
            #[cfg(test)]
            {
                left -= 1;
                if left == 0 {
                    break;
                }
            }
        }
        if let Some(ended) = run {
            self.count_run(ended, now_us);
        }
        self.publish_ended(now_us);
    }

    /// Settles one verdict with one look at its upload: the frame's checks, its session and its sequence, and then the upload's own terms.
    ///
    /// `first` holds the header of the fragment that this call of [`take_verdicts`](Self::take_verdicts) settled just ahead of this one, where that fragment passed and belongs to the same upload. A frame whose header agrees with it in every field of the session, the upload and the manifest ([`same_upload`]) passes the checks of those fields with it, since nothing between the two verdicts changes a session or an upload. Every other frame is checked whole, and its header takes the place in `first` once it passes.
    fn settle_verdict(
        &mut self,
        verdict: &Verdict<Place>,
        first: &mut Option<[u8; HEADER_LEN]>,
        now_us: u64,
    ) -> Result<(), DropReason> {
        let place = verdict.place;
        let lost = self.volume.is_lost();
        let failed = match verdict.checked().tagged() {
            _ if verdict.passed => None,
            true => Some(Unsettled::upload(DropReason::Body)),
            false => Some(Unsettled::frame(DropReason::Unauthenticated)),
        };
        let Some((put, packet)) = self.put.placed_mut(&mut self.requests, place) else {
            return Err(failed.map_or(DropReason::Declined, |refused| refused.reason));
        };
        let checked = failed.map_or(Ok(()), Err).and_then(|()| {
            let (head, rest) =
                (packet.bytes().split_first_chunk()).ok_or(Unsettled::upload(DropReason::Body))?;
            let frame = accepted_put_data(head, rest).ok_or(Unsettled::upload(DropReason::Body))?;
            let frame = (self.ring)
                .authenticate_checked(&frame, put.peer(), verdict)
                .map_err(|_| Unsettled::upload(DropReason::Unauthenticated))?;
            (frame.check_body(self.crc)).map_err(|_| Unsettled::upload(DropReason::Body))?;
            let further = (first.as_ref()).is_some_and(|first| same_upload(first, head));
            let session = match further {
                true => self.sessions.admit_further(&frame),
                false => self.sessions.admit_checked(&frame).map(|_| ()),
            };
            session.map_err(Unsettled::session)?;
            Ok((head, frame.header(), further))
        });
        let refused = match checked {
            Ok((head, header, further)) if !lost && put.settles(place, &header, further) => {
                if !further {
                    *first = Some(*head);
                }
                self.put.pass_place(put, place);
                return Ok(());
            }
            Ok(_) => Unsettled::upload(DropReason::Declined),
            Err(refused) => refused,
        };
        self.settle_checked(place, Some(Err(refused)), lost, now_us);
        Err(refused.reason)
    }

    /// `checked` is `None` where the lane no longer holds the frame of `place`; the call then changes nothing. The return value indicates whether the upload accepted the frame, whose caller then owes the upload one [`count_run`](Self::count_run). Volume loss takes precedence over a check's result and ends the upload with `OwnerUnavailable`. Otherwise, a refusal with `ends == false` affects only the frame; a refusal with `ends == true` ends the upload with `IntegrityError`.
    fn settle_checked(
        &mut self,
        place: Place,
        checked: Option<Result<AdmittedData, Unsettled>>,
        lost: bool,
        now_us: u64,
    ) -> bool {
        let (requests, serve) = (&mut self.requests, &mut self.serve);
        let Some(checked) = checked else {
            return false;
        };
        let settled = match checked {
            _ if lost => Err(Status::OwnerUnavailable),
            Ok((session, ref header)) => Ok((session, header)),
            Err(Unsettled { ends: false, .. }) => {
                self.put.refuse_place(requests, serve, place, now_us);
                return false;
            }
            Err(_) => Err(Status::IntegrityError),
        };
        (self.put).settle_place(requests, serve, place, settled, now_us)
    }

    /// Looks once at the upload `table` behind fragments of it that passed.
    fn count_run(&mut self, table: RequestId, now_us: u64) {
        self.put.count(
            &mut self.requests,
            &mut self.serve,
            &mut self.volume,
            self.receive,
            table,
            now_us,
        );
    }

    #[cfg(test)]
    pub(super) fn settle_held(&mut self, now_us: u64) -> Vec<Option<Result<(), DropReason>>> {
        let held = HELD_PLACES.with(|held| held.borrow_mut().as_mut().map(std::mem::take));
        let mut settle = |place| {
            let mut outcomes = [None];
            self.settle_data([Some(place)], [None], &mut outcomes, now_us);
            outcomes[0]
        };
        held.unwrap_or_default()
            .into_iter()
            .map(&mut settle)
            .collect()
    }

    fn take_granted_ahead(&mut self, now_us: u64) {
        self.settle_ahead(now_us);
        self.end_takes(now_us);
    }

    fn settle_ahead(&mut self, now_us: u64) {
        while let Some(place) = self.put.take_ahead(&self.requests) {
            let held = self.put.held_ahead(&self.requests, place);
            let hold = held.and_then(|(packet, peer)| {
                let (count, _) = raw_count_and_flags(packet.bytes())?;
                let body = put_body_at(packet.bytes())..packet.len();
                let hold = self.receive.hold_inner(packet, body).ok()?;
                Some((hold, peer, goes_at_once(place, count)))
            });
            if let Some((hold, peer, at_once)) = hold {
                let keep = self.next_handed(now_us);
                self.hands_now |= at_once;
                self.handing[keep] = Some((place, hold, peer));
                self.handed = keep + 1;
                self.offer_behind(place.table(), now_us);
                continue;
            }
            let mut outcomes = [None];
            self.settle_data([Some(place)], [None], &mut outcomes, now_us);
            if let Some(Err(reason)) = outcomes[0] {
                self.report.handled -= 1;
                self.drop_as(reason, 1);
            }
            self.put.offer_ahead(
                &mut self.requests,
                &mut self.serve,
                &mut self.volume,
                self.receive,
                place.table(),
                now_us,
            );
        }
    }

    fn offer_behind(&mut self, table: RequestId, now_us: u64) {
        let kept = &mut self.unoffered[..];
        if kept[..self.unoffered_len].contains(&Some(table)) {
            return;
        }
        match kept.get_mut(self.unoffered_len) {
            Some(free) => {
                *free = Some(table);
                self.unoffered_len += 1;
            }
            None => self.offer(table, now_us),
        }
    }

    fn open_put_data(
        &mut self,
        verified: Result<HeaderAuthenticated<'_, '_>, AuthError>,
    ) -> Result<Opened, DropReason> {
        let frame = verified.map_err(|_| DropReason::Unauthenticated)?;
        self.sessions
            .admit_header(&frame)
            .map_err(|_| DropReason::Session)
    }

    fn settle_data<const N: usize>(
        &mut self,
        places: [Option<Place>; N],
        resent: [Option<(PacketLease<'m>, Received)>; N],
        outcomes: &mut [Option<Result<(), DropReason>>; N],
        now_us: u64,
    ) {
        let lost = self.volume.is_lost();
        let mut checked: [Option<Result<AdmittedData, Unsettled>>; N] = [None; N];
        {
            let parsed: [Option<(Frame<'_>, PeerId)>; N] = std::array::from_fn(|at| {
                let (bytes, peer) = match (&places[at], &resent[at]) {
                    (Some(place), _) => {
                        let (packet, peer) = self.put.placed(&self.requests, *place)?;
                        (packet.bytes(), peer)
                    }
                    (None, Some((lease, meta))) => (lease.bytes(), meta.peer?),
                    (None, None) => return None,
                };
                parse(self.crc, bytes, false)
                    .ok()
                    .map(|frame| (frame, peer))
            });
            let pass = BodyPass(&self.ring, self.config.endpoint);
            for (at, verdict) in in_groups(&pass, &parsed).into_iter().enumerate() {
                checked[at] = verdict.map(|verdict| {
                    let frame =
                        verdict.map_err(|_| Unsettled::frame(DropReason::Unauthenticated))?;
                    (frame.check_body(self.crc))
                        .map_err(|_| Unsettled::upload(DropReason::Body))?;
                    let session =
                        (self.sessions.admit_checked(&frame)).map_err(Unsettled::session)?;
                    Ok((session, frame.header()))
                });
            }
        }
        for (at, resent) in resent.into_iter().enumerate() {
            if let Some(place) = places[at] {
                // An earlier place of the group can have ended the upload, and with it this place.
                let held = self.put.placed(&self.requests, place).is_some();
                let missing = Err(Unsettled::upload(DropReason::Body));
                let settled = held.then(|| checked[at].unwrap_or(missing));
                let passed = self.settle_checked(place, settled, lost, now_us);
                if passed {
                    self.count_run(place.table(), now_us);
                }
                outcomes[at] = Some(match checked[at] {
                    Some(Err(refused)) => Err(refused.reason),
                    _ => declined(passed),
                });
            } else if let (Some((lease, _)), Some(checked)) = (resent, checked[at]) {
                let checked = checked.map_err(|refused| refused.reason);
                outcomes[at] = Some(checked.and_then(|(session, header)| {
                    declined(self.put.resent(
                        &mut self.requests,
                        &mut self.serve,
                        (session, &header),
                        lease,
                        now_us,
                    ))
                }));
            }
        }
    }

    /// Hands one received frame to the session table and the transfer core, with the lookup context its window prepared for it if any, and returns the reason of the first check it failed when it was not accepted. `bytes` is a lone datagram's bytes or one frame of a packed datagram, and `meta` describes the datagram that carried it.
    fn accept(
        &mut self,
        bytes: &[u8],
        meta: Received,
        prepared: Option<&PreparedLookup<'s, P>>,
        tag: Option<[u8; TAG_LEN]>,
        now_us: u64,
    ) -> Result<(), DropReason> {
        debug_assert!(!is_put_data(bytes));
        let (frame, peer) = match parse_received(self.crc, bytes, meta) {
            Ok(parsed) => parsed,
            Err(reason) => {
                if reason == DropReason::Version {
                    self.note_foreign(bytes, meta, now_us);
                }
                return Err(reason);
            }
        };
        self.take_frame(&frame, peer, prepared, tag, now_us)
    }

    /// A tagged frame from another wire version creates a pending answer for its peer when the peer's slot is empty and `now_us >= from_us`. Clearing the slot starts a [`FOREIGN_ANSWER_US`] cooldown, even for a discarded answer.
    #[cold]
    fn note_foreign(&mut self, bytes: &[u8], meta: Received, now_us: u64) {
        let Some(foreign) = Foreign::read(bytes, meta.truncated).filter(|foreign| foreign.tagged)
        else {
            return;
        };
        let Some((owed, from_us)) = meta
            .peer
            .and_then(|peer| self.foreign.get_mut(usize::from(peer.0)))
        else {
            return;
        };
        if owed.is_none() && now_us >= *from_us {
            *owed = Some(foreign);
            self.foreign_waiting += 1;
        }
    }

    #[cold]
    fn answer_foreign(&mut self, now_us: u64) {
        let admitted = (self.volume.serving_token()).is_some_and(|token| self.admits_reply(token));
        for at in 0..self.foreign.len() {
            let Some(foreign) = self.foreign[at].0 else {
                continue;
            };
            if admitted {
                let header = foreign.answer();
                let datagram = Outgoing {
                    peer: PeerId(at as u16),
                    header: &header,
                    payload: [Payload::EMPTY; 2],
                };
                match self.transport.send(&[datagram]) {
                    Ok(0) | Err(DatagramError::RecoveryDue) => return,
                    Ok(_) => self.report.sent += 1,
                    Err(_) => self.report.failed += 1,
                }
            }
            self.foreign[at] = (None, now_us.saturating_add(FOREIGN_ANSWER_US));
            self.foreign_waiting -= 1;
        }
    }

    /// Hands the parsed frame `frame` from `peer` to the session table and the transfer core, with the lookup context its window prepared for it if any, and returns the reason of the first check it failed when it was not accepted. A GET frame with no such context is prepared here as a window of one key when `lookup_work` covers `AHEAD`: its route and bucket hints precede its authentication, its staging follows a verified tag, and its entry leaves the lookahead on either outcome.
    fn take_frame(
        &mut self,
        frame: &Frame<'_>,
        peer: PeerId,
        prepared: Option<&PreparedLookup<'s, P>>,
        tag: Option<[u8; TAG_LEN]>,
        now_us: u64,
    ) -> Result<(), DropReason> {
        // The scalar GET path uses one-key lookahead when `lookup_work >= AHEAD`.
        let lone = prepared.is_none()
            && frame.header().kind == Kind::Get
            && self.config.lookup_work >= AHEAD;
        if lone {
            self.preparation
                .derive_ahead(std::slice::from_ref(&frame.header().key), 0);
            self.preparation.hint_head();
        }
        let authenticated = match tag {
            Some(tag) => self.ring.authenticate_tagged(frame, peer, tag),
            None => {
                self.ring
                    .authenticate(frame, peer, self.config.endpoint, Direction::ClientToOwner)
            }
        };
        // The entry leaves the lookahead on either outcome of the authentication.
        let own;
        let prepared = if lone {
            if authenticated.is_ok() {
                self.preparation.stage_first();
            }
            own = self.preparation.take(0, &frame.header().key);
            Some(&own)
        } else {
            prepared
        };
        let frame = authenticated.map_err(|_| DropReason::Unauthenticated)?;
        let header = frame.header();
        match header.kind {
            Kind::Hello => {
                let challenge = self.sessions.on_hello(&frame).map_err(|reject| {
                    // An exhausted epoch retired the peer in the session table, so its buffered work and its kept INVALIDATED answers leave here, as at a spent send sequence.
                    if reject == SessionReject::Exhausted {
                        self.retire_peer(peer, now_us, None);
                        // The peer opens no session again, so an INVALIDATE it holds answers no one: its entry, its page write and every other asker's answer stand.
                        self.held.forget(peer);
                    }
                    DropReason::Session
                })?;
                declined(self.reply(challenge))
            }
            Kind::Confirm => {
                let token = self
                    .volume
                    .serving_token()
                    .filter(|token| self.admits_reply(*token))
                    .ok_or(DropReason::Declined)?;
                if grant_lost(&self.volume, &mut self.admission) {
                    return Err(DropReason::Declined);
                }
                let tenure = super::owner_view::tenure_of(token);
                let mut activation = self
                    .sessions
                    .on_confirm(&frame)
                    .map_err(|_| DropReason::Session)?;
                if activation.replaced.is_some() {
                    self.retire_peer(peer, now_us, None);
                }
                // A session binds its tenure once, at activation; a repeat CONFIRM answers only under that tenure.
                match self.sessions.tenure(peer) {
                    None => self.sessions.bind_tenure(peer, tenure),
                    Some(bound) if bound != tenure => return Err(DropReason::Declined),
                    Some(_) => {}
                }
                activation.ready.tenure = Some(tenure);
                declined(self.reply(activation.ready))
            }
            Kind::WhoHolds | Kind::Probe => self.take_question(&frame),
            Kind::Get | Kind::Ack | Kind::Cancel => {
                // The session is read where `admit` returned it. Moving it out of the `Result` would copy it to a second slot with loads wider than the stores that just wrote it, and such a load waits until those stores have left the store buffer.
                let admitted = self.sessions.admit(&frame);
                let Ok(session) = admitted.as_ref() else {
                    return Err(DropReason::Session);
                };
                match header.kind {
                    Kind::Get => {
                        self.report.get_frames += 1;
                        // A fresh generation means the client has left the bound GET. `supersede` frees its wire binding; the draining GET retains its table slot and peer share until release.
                        let wire = RequestId::from_wire(header.request);
                        self.serve
                            .supersede(&mut self.requests, session.peer, wire, now_us);
                        // Release ended requests whose reads the volume confirms have drained so their slots are available for GET admission.
                        if self.requests.census().draining > 0 && self.serve.take_release_due() {
                            self.release(now_us);
                        }
                        if self
                            .serve
                            .make_place(&mut self.requests, session.peer, wire, now_us)
                        {
                            self.release(now_us);
                        }
                        let outcome = self
                            .serve
                            .get(&mut self.requests, *session, &header, now_us);
                        if outcome == GetOutcome::Refused(Status::RequestPressure)
                            && self.requests.census().draining > 0
                        {
                            self.serve.count_refused_draining();
                        }
                        if let GetOutcome::Read { id, deadline_us } = outcome {
                            self.start_read(
                                (id, session.peer),
                                &header.key,
                                prepared,
                                deadline_us,
                                now_us,
                                false,
                            );
                        }
                        if self.holds_parked(outcome, session, &header, now_us) {
                            let answer = self.serve.queue_parked(
                                session.peer,
                                WireRequest {
                                    epoch: session.epoch,
                                    request: header.request,
                                },
                                header.key,
                            );
                            self.parked.count_answer(answer);
                        } else if outcome == GetOutcome::Duplicate {
                            let wire = RequestId::from_wire(header.request);
                            if let Route::Same {
                                active: Some(id), ..
                            } = self.requests.lookup(session.peer, wire, Operation::Get)
                            {
                                self.answer_read(id, now_us);
                            }
                        }
                    }
                    Kind::Ack => {
                        let repeated =
                            self.serve
                                .ack(&mut self.requests, *session, &header, now_us);
                        self.regrant = true;
                        // An accepted ACK drops the chunks its receipt passed, and a dropped chunk frees a buffer for the read's next command, so the grant pass visits the ACK's request.
                        let wire = RequestId::from_wire(header.request);
                        if let Route::Same {
                            active: Some(id), ..
                        } = self.requests.lookup(session.peer, wire, Operation::Get)
                        {
                            set_slot(&mut self.wanting, id.slot());
                        }
                        if let Some(id) = repeated {
                            self.answer_read(id, now_us);
                        }
                    }
                    _ => {
                        // A fresh-generation CANCEL supersedes the GET bound to the same peer and wire slot.
                        let wire = RequestId::from_wire(header.request);
                        self.serve
                            .supersede(&mut self.requests, session.peer, wire, now_us);
                        self.serve
                            .cancel(&mut self.requests, *session, &header, now_us);
                    }
                }
                Ok(())
            }
            Kind::PutBegin | Kind::PutPrepare | Kind::PutCancel => {
                let session = self
                    .sessions
                    .admit(&frame)
                    .map_err(|_| DropReason::Session)?;
                if header.flags != 0 && self.put.ahead() == 0 {
                    return Err(DropReason::Declined);
                }
                let open = self.fill_open();
                if header.kind == Kind::PutBegin {
                    let wire = RequestId::from_wire(header.request);
                    let ended =
                        self.serve
                            .supersede(&mut self.requests, session.peer, wire, now_us);
                    if ended {
                        self.release(now_us);
                    }
                }
                let taken = self.put.take(
                    &mut self.requests,
                    &mut self.serve,
                    &mut self.volume,
                    &self.permits,
                    open,
                    self.coverage.as_ref(),
                    session,
                    &header,
                    now_us,
                );
                self.settle_ahead(now_us);
                declined(taken)
            }
            Kind::Invalidate => {
                let session = self
                    .sessions
                    .admit(&frame)
                    .map_err(|_| DropReason::Session)?;
                if self.mutation_open().is_err() || self.permits.check(session.peer).is_err() {
                    return Err(DropReason::Declined);
                }
                declined(self.take_invalidate(session, &header))
            }
            Kind::PutData
            | Kind::Challenge
            | Kind::Ready
            | Kind::Data
            | Kind::Error
            | Kind::PutAuthority
            | Kind::PutReady
            | Kind::PutAck
            | Kind::PutResult
            | Kind::PutError
            | Kind::Holder
            | Kind::WrongOwner
            | Kind::Heartbeat
            | Kind::ProbeReply
            | Kind::Invalidated
            | Kind::Parked => Err(DropReason::Kind),
        }
    }

    /// Whether the GET frame `header` of `session`, which the serve core took at `now_us` with `outcome`, names a request the owner holds parked ahead of its deadline, so the frame draws its one PARKED answer: a fresh request whose read found the key missing and joined a fill of it, or a duplicate of a live request in the parked table. A frame of an ended one or of a refused one draws none, and neither does a frame taken at or past the request's deadline, which the same turn ends `TimedOut`. With no GET parked the answer is `false` before any table is read.
    #[inline]
    fn holds_parked(
        &self,
        outcome: GetOutcome,
        session: &Admitted,
        header: &Header,
        now_us: u64,
    ) -> bool {
        #[cfg(test)]
        if super::parked::planted(super::parked::Plant::NoAnswer) {
            return false;
        }
        #[cfg(test)]
        if super::parked::planted(super::parked::Plant::AnswerEvery)
            && outcome == GetOutcome::Duplicate
        {
            return true;
        }
        if self.parked.is_empty() {
            return false;
        }
        let id = match outcome {
            GetOutcome::Read { id, .. } => Some(id),
            // The serve core answers `Duplicate` only for a live request, which the namespace still binds to the frame's wire identity.
            GetOutcome::Duplicate => {
                let wire = RequestId::from_wire(header.request);
                match self.requests.lookup(session.peer, wire, Operation::Get) {
                    Route::Same { active, .. } => active,
                    _ => None,
                }
            }
            GetOutcome::Replayed
            | GetOutcome::Dropped
            | GetOutcome::Refused(_)
            | GetOutcome::Waiting => None,
        };
        id.is_some_and(|id| {
            self.parked.holds(id)
                && (self.requests.serve(id)).is_some_and(|serve| now_us < serve.deadline_us())
        })
    }

    #[inline]
    fn answer_read(&mut self, id: RequestId, now_us: u64) {
        #[cfg(test)]
        if super::parked::planted(super::parked::Plant::NoAnswer) {
            return;
        }
        let bound = (self.bound.get(usize::from(id.slot())))
            .is_some_and(|read| read.is_some_and(|read| read.request == id));
        if (bound || self.seats.waits(id))
            && self.read_admission().is_ok()
            && let Some(answer) = self.serve.answer_read(&mut self.requests, id, now_us)
        {
            self.parked.count_answer(answer);
        }
    }

    /// Answers `question`, an authenticated WHO HOLDS or PROBE: queues the HOLDER, or for a PROBE the WRONG OWNER, for its peer, or returns the reason of the first check the question failed.
    #[inline]
    fn take_question(&mut self, question: &Authenticated<'_, '_>) -> Result<(), DropReason> {
        let header = question.header();
        debug_assert!(matches!(header.kind, Kind::WhoHolds | Kind::Probe));
        let peer = question.peer();
        if self.ownership[usize::from(peer.0)].is_some() {
            return Err(DropReason::Declined);
        }
        #[cfg(test)]
        if super::driver_tests::planted(super::driver_tests::Plant::HolderInTheRing)
            && self.serve.replies_full(peer)
        {
            return Err(DropReason::Declined);
        }
        let query =
            super::ownership::OwnershipBody::decode(header.kind, question.frame().raw_body())
                .map_err(|_| DropReason::Malformed)?;
        let token = self
            .volume
            .serving_token()
            .filter(|token| token.shard == query.shard)
            .ok_or(DropReason::Declined)?;
        let own = super::owner_view::tenure_of(token);
        let (kind, binding) = if header.kind == Kind::Probe {
            self.sessions
                .admit(question)
                .map_err(|_| DropReason::Session)?;
            if self.sessions.tenure(peer) != Some(own)
                || query
                    .tenure
                    .is_some_and(|t| (t.generation, t.epoch) >= (own.generation, own.epoch))
            {
                return Err(DropReason::Declined);
            }
            (Kind::WrongOwner, Some(own))
        } else {
            (Kind::Holder, None)
        };
        self.queue_ownership(usize::from(peer.0), (Header { kind, ..header }, binding));
        Ok(())
    }

    fn reply(&mut self, step: Bootstrap) -> bool {
        let Some(slot) = self.replies.get_mut(usize::from(step.peer.0)) else {
            return false;
        };
        self.waiting += u32::from(slot.is_none());
        *slot = Some(step);
        true
    }

    /// Looks `key` up afresh and starts the read of the object it finds for request `id` of `peer`, the lookup's right handed straight to the read, or parks the request as a follower of the key's fill when the lookup proves the key missing and the follower caps admit it, or ends the request with the refusal's status. The lookup starts from the route in `prepared`, the context the frame's window took for it, when that context is for `key`, the authenticated key, and validates and reserves as an unrouted lookup does either way.
    /// With shaped egress, [`ServeCore::admit_bytes`] admits a read only if the shaper can send the bytes ahead of it and the object's byte bound 1.6 ms ahead of the request's deadline.
    fn start_read(
        &mut self,
        (id, peer): (RequestId, PeerId),
        key: &[u8; 32],
        prepared: Option<&PreparedLookup<'s, P>>,
        deadline_us: u64,
        now_us: u64,
        waited: bool,
    ) {
        if let Err(status) = self.read_admission() {
            return self
                .serve
                .read_refused(&mut self.requests, id, status, now_us);
        }
        let scalar;
        let prepared = match prepared.and_then(|prepared| prepared.for_key(key)) {
            Some(prepared) => prepared,
            None => {
                scalar = self.preparation.scalar(key);
                &scalar
            }
        };
        let (max_observers, cap) = self.parked.limit(peer);
        let holder = Holder::new(peer.0);
        let mut work = WorkBudget::new(self.config.lookup_work);
        let (retries, registration) = (self.config.lookup_retries, &mut self.registration);
        let (serve, requests) = (&mut self.serve, &mut self.requests);
        let (seats, mut asked) = (&self.seats, None);
        let admit = |bound: ByteBound<'_>| {
            let (cost, fits) = seats.asks(bound.bytes(false), waited);
            asked = Some((cost, fits));
            fits && serve.admit_bytes(requests, id, |look| bound.bytes(look), now_us)
        };
        // With joins off a miss ends at the lookup, as a GET's lookup alone answers it.
        let started = if self.parked.enabled() {
            self.volume.read_or_join_prepared(
                registration,
                prepared,
                (holder, max_observers),
                retries,
                &mut work,
                deadline_us,
                admit,
            )
        } else {
            self.volume
                .read_key_prepared(
                    registration,
                    prepared,
                    holder,
                    retries,
                    &mut work,
                    deadline_us,
                    admit,
                )
                .map(KeyRead::Started)
        };
        let status = match started {
            Ok(KeyRead::Started(op)) => {
                let cost = asked.map_or(self.seats.cost(0), |(cost, _)| cost);
                return self.bind(id, op, cost);
            }
            Err(KeyReadError::Read(ReadRefusal::Declined))
                if asked
                    .is_some_and(|(cost, fits)| !fits && self.seats.wait(id, cost.bytes, None)) =>
            {
                return;
            }
            Ok(KeyRead::Joined(follower)) => {
                let entry = Entry {
                    request: id,
                    peer,
                    follower,
                };
                let (put, requests) = (&self.put, &self.requests);
                return self.parked.park(entry, |fill| put.produces(requests, fill));
            }
            Err(KeyReadError::Lookup(error)) => lookup_status(error),
            Err(KeyReadError::Join(JoinError::FollowerLimit)) => {
                self.parked.saturated(cap);
                Status::RequestPressure
            }
            Err(KeyReadError::Join(JoinError::Contended)) => Status::Contended,
            // The lookup proves the key missing before the join exhausts `lookup_work`, so the GET retains `Missing`, and the report counts the join that no cap refused.
            Err(KeyReadError::Join(JoinError::BudgetExhausted)) => {
                self.parked.exhausted();
                Status::Missing
            }
            // `seek` answers `NoFill` as `Missing`, and the lookup routed the key, so the index is live; `Corrupt` means a malformed table poisoned its gate.
            Err(KeyReadError::Join(
                JoinError::NoIndex | JoinError::NoFill | JoinError::Corrupt,
            )) => {
                self.report.defects += 1;
                Status::OwnerUnavailable
            }
            Err(KeyReadError::Read(refusal)) => self.read_refusal(refusal),
            // `start` checked that the registration and the volume serve one storage.
            Err(KeyReadError::ForeignRegistration) => {
                self.report.defects += 1;
                Status::OwnerUnavailable
            }
        };
        self.serve
            .read_refused(&mut self.requests, id, status, now_us);
    }

    /// `Ok` while the owner admits reads, else the status a read is refused with: `OwnerUnavailable` after a turn unwound while the owner is open or once its volume is lost, however the loss was seen, `Closed` once it closed, and under the serving authority's denial `Missing` while it withholds reads and `OwnerUnavailable` for every other denial.
    fn read_admission(&self) -> Result<(), Status> {
        match self.admission {
            Admission::Closed => return Err(Status::Closed),
            Admission::Lost => return Err(Status::OwnerUnavailable),
            Admission::Open | Admission::Draining(_) if self.poisoned || self.volume.is_lost() => {
                return Err(Status::OwnerUnavailable);
            }
            Admission::Open | Admission::Draining(_) => {}
        }
        #[cfg(test)]
        if matches!(self.admission, Admission::Draining(_))
            && super::owner_drain_tests::planted(super::owner_drain_tests::Plant::HitsRefused)
        {
            return Err(Status::OwnerUnavailable);
        }
        self.volume
            .admit_authority_at_sample(
                crate::failover::serving::Operation::Get,
                self.volume.serving_token(),
            )
            .map(|_| ())
            .map_err(|denial| match denial {
                crate::failover::serving::Denial::Withheld => Status::Missing,
                _ => Status::OwnerUnavailable,
            })
    }

    /// The status of a refused read, counting a defect and closing admission on a lost volume.
    fn read_refusal(&mut self, refusal: ReadRefusal) -> Status {
        let (status, defect) = refusal_status(refusal);
        self.report.defects += u64::from(defect);
        if refusal == ReadRefusal::Lost {
            self.admission.lose();
        }
        status
    }

    /// Binds the read `op` the volume started to request `id`.
    fn bind(&mut self, id: RequestId, op: ReadOp, cost: Cost) {
        self.serve.read_started(&mut self.requests, id);
        let exhausted = !self.volume.more_to_read(op);
        if !exhausted && self.serve.wants_grant(&self.requests, id) {
            set_slot(&mut self.wanting, id.slot());
            self.regrant = true;
        }
        self.seats.take(id.slot(), cost);
        self.bound[usize::from(id.slot())] = Some(Bound {
            request: id,
            op,
            done: false,
            exhausted,
            cancelled: false,
        });
        self.by_op[op.slot as usize] = Some(id.slot());
    }

    /// The turn's wake and detach pass: at most `follow.wake` visits to a check's fills or to owed entries from the persistent cursor. The pass runs only while a GET is parked and a PUT fill departed, an entry is owed a visit, a check is under way or due, or the read admission changed. Each visit detaches an ended request's follower; ends a request the owner no longer admits reads for, or whose deadline passed, with that cause; or acquires the version the producer published under the read credit and starts the read under the request's deadline. The read checks the manifest against the GET's caps at its first chunk. The producer's terminal, or the observation's, acquisition's or read's refusal, ends the request with that cause. Pending, contended and budget-short followers stay parked; contended and budget-short ones are owed another visit. Ahead of the pass, a request whose acquisition an earlier turn unwound in is counted among the requests a wake ended and, unless it ended in between, ends with the read admission's status, as a parked request does behind an unwound turn; its end empties the answer the reply ring still queues for it.
    fn wake(&mut self, now_us: u64) {
        // A note that stands here was left by a turn that unwound inside the acquisition, which leaves the owner poisoned, so the admission refuses.
        if let Some(id) = self.waking.take()
            && let Err(status) = self.read_admission()
        {
            self.parked.ended(id, status);
            self.serve
                .read_refused(&mut self.requests, id, status, now_us);
        }
        // Departures while no GET is parked owe no visit.
        let departed = self.put.take_departed();
        if self.parked.is_empty()
            || (departed.is_none() && !self.parked.has_work(now_us, self.read_admission()))
        {
            return self.parked.rest();
        }
        self.wake_pass(now_us, departed);
    }

    /// The pass of a turn that has work, as [`wake`](Self::wake) states, after the PUT core's `departed` fills, if any; kept out of line so the turns without work stay short.
    #[inline(never)]
    fn wake_pass(&mut self, now_us: u64, departed: Option<Departed>) {
        let mut left = false;
        if let Some(departed) = departed {
            for fill in departed.fills.into_iter().flatten() {
                self.parked.departed(fill);
            }
            if departed.more {
                self.parked.owe_all();
            }
        }
        self.parked.begin_pass(now_us, self.read_admission());
        let retries = self.config.lookup_retries;
        // A check that finds its fill pending records it for the pass; any other observation owes the fill's followers a visit.
        while let Some(slot) = self.parked.check() {
            let mut work = WorkBudget::new(self.config.lookup_work);
            let follower = &self.parked.entry(slot).follower;
            if self.volume.joined_wait(follower, retries, &mut work)
                == Err(JoinedReadError::Pending)
            {
                self.parked.note_pending(slot);
            } else {
                self.parked.owe_fill_of(slot);
            }
        }
        self.parked.begin_visits();
        while let Some(slot) = self.parked.visit() {
            let entry = self.parked.entry(slot);
            let id = entry.request;
            let Some(deadline_us) = self
                .requests
                .serve(id)
                .filter(|_| !self.requests.get_is_ended(id))
                .map(|serve| serve.deadline_us())
            else {
                #[cfg(test)]
                if super::parked::planted(super::parked::Plant::ReleaseParked) {
                    continue;
                }
                let follower = self.parked.take(slot).follower;
                #[cfg(test)]
                if super::parked::planted(super::parked::Plant::DetachAborts) {
                    let key = *follower.key();
                    let _ = self.invalidate(&key, PLANT_TRIES, &mut WorkBudget::new(PLANT_WORK));
                }
                follower.detach();
                self.parked.detached(id);
                left = true;
                continue;
            };
            let checked = match self.read_admission() {
                Ok(()) if now_us >= deadline_us => Err(Status::TimedOut),
                checked => checked,
            };
            let mut work = WorkBudget::new(self.config.lookup_work);
            // A pending or busy follower stays parked in its slot, as does one whose fill a check or visit of this pass found pending; an ended fill takes the full read path.
            let observed = match checked {
                Err(status) => Err(status),
                Ok(()) if self.parked.found_pending(slot) => continue,
                Ok(()) => match self.volume.joined_wait(&entry.follower, retries, &mut work) {
                    Ok(()) => Ok(()),
                    Err(JoinedReadError::Pending) => {
                        self.parked.note_pending(slot);
                        continue;
                    }
                    Err(error) => match joined_status(error) {
                        // A busy gate or a short budget is retried by a later pass.
                        None => {
                            self.parked.owe(slot);
                            continue;
                        }
                        Some((status, defect)) => {
                            self.report.defects += u64::from(defect);
                            Err(status)
                        }
                    },
                },
            };
            let status = match observed {
                // A dropped follower detaches.
                Err(status) => {
                    drop(self.parked.take(slot));
                    status
                }
                Ok(()) => {
                    let Entry {
                        request: id,
                        peer,
                        follower,
                    } = self.parked.take(slot);
                    self.waking = Some(id);
                    let (serve, requests) = (&mut self.serve, &mut self.requests);
                    let (seats, mut asked, mut version) = (&self.seats, None, None);
                    let joined = self.volume.read_joined(
                        follower,
                        Holder::new(peer.0),
                        retries,
                        &mut work,
                        deadline_us,
                        |bound| {
                            let (cost, fits) = seats.asks(bound.bytes(false), false);
                            asked = Some((cost, fits));
                            version = Some(bound.id());
                            fits && serve.admit_bytes(
                                requests,
                                id,
                                |look| bound.bytes(look),
                                now_us,
                            )
                        },
                    );
                    self.waking = None;
                    match joined {
                        Ok(op) => {
                            self.parked.woke(id);
                            left = true;
                            self.serve.woke(&mut self.requests, id, now_us);
                            let cost = asked.map_or(self.seats.cost(0), |(cost, _)| cost);
                            self.bind(id, op, cost);
                            continue;
                        }
                        // The declined read released its right and its follower detached, so the key's object can change before a seat comes: the request waits with the identity of the version it joined.
                        Err(JoinedRefusal::Read(ReadRefusal::Declined))
                            if asked.is_some_and(|(cost, fits)| {
                                !fits && self.seats.wait(id, cost.bytes, version)
                            }) =>
                        {
                            self.parked.woke(id);
                            left = true;
                            self.serve.woke(&mut self.requests, id, now_us);
                            continue;
                        }
                        Err(JoinedRefusal::Read(refusal)) => self.read_refusal(refusal),
                        Err(JoinedRefusal::Follower(follower, error)) => match joined_status(error)
                        {
                            None => {
                                let entry = Entry {
                                    request: id,
                                    peer,
                                    follower,
                                };
                                let (put, requests) = (&self.put, &self.requests);
                                self.parked.put(entry, |fill| put.produces(requests, fill));
                                self.parked.owe(slot);
                                continue;
                            }
                            Some((status, defect)) => {
                                self.report.defects += u64::from(defect);
                                status
                            }
                        },
                    }
                }
            };
            self.parked.ended(id, status);
            left = true;
            self.serve
                .read_refused(&mut self.requests, id, status, now_us);
        }
        if left {
            self.call_for_maintenance();
        }
    }

    /// Releases every ended request whose read the volume proves drained, unbinding the read.
    /// Starts each newly admitted GET's read at `now_us`.
    fn release(&mut self, now_us: u64) {
        let Self {
            requests,
            serve,
            volume,
            bound,
            by_op,
            parked,
            seats,
            #[cfg(test)]
            release_asks,
            ..
        } = self;
        serve.release_drained(requests, now_us, |id| {
            #[cfg(test)]
            {
                *release_asks += 1;
            }
            // A parked request's slot is released once the wake pass detached its follower.
            let held = parked.holds(id);
            #[cfg(test)]
            let held = held && !super::parked::planted(super::parked::Plant::ReleaseParked);
            if held {
                return false;
            }
            let Some(at) = bound.get_mut(usize::from(id.slot())) else {
                return true;
            };
            match *at {
                Some(read) if read.request == id => {
                    let drained = volume.read_drained(read.op);
                    #[cfg(test)]
                    let drained = drained || RELEASE_UNDRAINED.get();
                    if !drained {
                        return false;
                    }
                    // The volume may already have reused the drained read's slot for a later read, whose mapping stays.
                    let slot = &mut by_op[read.op.slot as usize];
                    if *slot == Some(id.slot()) {
                        *slot = None;
                    }
                    seats.give(id.slot());
                    *at = None;
                    true
                }
                _ => {
                    seats.forget(id);
                    true
                }
            }
        });
        while let Some((id, peer, key, deadline_us)) = self.serve.take_woken(&self.requests) {
            self.start_read((id, peer), &key, None, deadline_us, now_us, false);
        }
    }

    /// Starts the reads of the requests that wait for a seat, each list in its order while its first request's bytes fit, at most `batch` of a list in a turn. A request that ended leaves its list, and one whose deadline passed ends `TimedOut`. A GET that never parked is looked up by its key afresh; a GET that joined a fill reads the version it joined or ends, as [`read_version`](Self::read_version) states.
    /// This pass prioritizes GETs for records above [`SMALL_BYTES`], giving the head GET first claim on released buffers and bytes.
    fn seat_waiting(&mut self, now_us: u64) {
        if self.seats.waiting() == 0 {
            return;
        }
        for list in 0..2 {
            let mut starts = self.config.batch;
            while starts > 0 {
                let Some(&(id, bytes, version)) = self.seats.waits[list].front() else {
                    break;
                };
                let live = (self.requests.serve(id))
                    .filter(|_| !self.requests.get_is_ended(id))
                    .map(|serve| (serve.peer(), serve.key(), serve.deadline_us()));
                let Some((peer, key, deadline_us)) = live else {
                    self.seats.waits[list].pop_front();
                    continue;
                };
                if now_us >= deadline_us {
                    self.seats.waits[list].pop_front();
                    self.serve
                        .read_refused(&mut self.requests, id, Status::TimedOut, now_us);
                    continue;
                }
                if !self.seats.fits(self.seats.cost(bytes)) {
                    break;
                }
                self.seats.waits[list].pop_front();
                starts -= 1;
                match version {
                    None => self.start_read((id, peer), &key, None, deadline_us, now_us, true),
                    Some(version) => {
                        self.read_version((id, peer), &key, version, deadline_us, now_us);
                    }
                }
            }
        }
    }

    /// Starts the read of `version`, the version request `id` of `peer` joined at its fill's end and then waited for a seat on with no right held: a lookup of `key` that joins no fill, whose read begins only where the object it finds is `version`. The request therefore reads the version it joined or ends with a status, and no byte of another object is read for it. An owner that no longer admits reads ends the request with the admission's status ahead of the lookup. The lookup goes by the key's fingerprint and compares no full key, so the object it finds is `version`, a later upload's object of the key, or another key's object under the same fingerprint. A lookup that ends with no right ends the request with the lookup's status ([`lookup_status`]): `Missing` or `Expired` where it finds no live object, and its own refusal's status otherwise. The read's checks of the object found stand ahead of the comparison (the volume's admission, the holder's rights, the layout, the response buffer and the operation record), and one that refuses ends the request with its refusal's status ([`refusal_status`]), whichever object was found. The comparison opens the read's last check: where the object found is not `version` the read is declined and the request ends `RequestPressure`, the status of a declined read. A read of `version` asks for its seat as a request that waited, so it stands behind no request of its list; one that again finds no seat goes back to its list with its version, and one whose bytes the shaped egress cannot send 1.6 ms ahead of its deadline ends `RequestPressure`, as any read does. Under a pressure status a client's GET ends with no byte, and its caller may submit a fresh GET, which the owner looks up by its key as it does any GET.
    fn read_version(
        &mut self,
        (id, peer): (RequestId, PeerId),
        key: &[u8; 32],
        version: AllocationId,
        deadline_us: u64,
        now_us: u64,
    ) {
        if let Err(status) = self.read_admission() {
            return self
                .serve
                .read_refused(&mut self.requests, id, status, now_us);
        }
        let prepared = self.preparation.scalar(key);
        let mut work = WorkBudget::new(self.config.lookup_work);
        let (serve, requests) = (&mut self.serve, &mut self.requests);
        let (seats, mut asked) = (&self.seats, None);
        let started = self.volume.read_key_prepared(
            &mut self.registration,
            &prepared,
            Holder::new(peer.0),
            self.config.lookup_retries,
            &mut work,
            deadline_us,
            |bound| {
                if bound.id() != version {
                    return false;
                }
                let (cost, fits) = seats.asks(bound.bytes(false), true);
                asked = Some((cost, fits));
                fits && serve.admit_bytes(requests, id, |look| bound.bytes(look), now_us)
            },
        );
        let status = match started {
            Ok(op) => {
                let cost = asked.map_or(self.seats.cost(0), |(cost, _)| cost);
                return self.bind(id, op, cost);
            }
            Err(KeyReadError::Read(ReadRefusal::Declined))
                if asked.is_some_and(|(cost, fits)| {
                    !fits && self.seats.wait(id, cost.bytes, Some(version))
                }) =>
            {
                return;
            }
            Err(KeyReadError::Lookup(error)) => lookup_status(error),
            Err(KeyReadError::Read(refusal)) => self.read_refusal(refusal),
            // `read_key_prepared` joins nothing, and `start` checked that the registration and the volume serve one storage.
            Err(KeyReadError::Join(_) | KeyReadError::ForeignRegistration) => {
                self.report.defects += 1;
                Status::OwnerUnavailable
            }
        };
        self.serve
            .read_refused(&mut self.requests, id, status, now_us);
    }

    /// Cancels the read of every request that ended while its read runs.
    /// The GET scheduler marks each logical end; this pass consumes that mark before visiting the reads bound at the ended slots.
    #[inline]
    fn cancel_ended(&mut self) {
        if self.serve.take_ends() {
            self.cancel_ended_reads();
        }
    }

    /// Out-of-line scan keeps the hot path in [`cancel_ended`](Self::cancel_ended) small.
    #[inline(never)]
    fn cancel_ended_reads(&mut self) {
        let ended = self.serve.ended_slots();
        // An ended request's parked follower detaches at its next visit.
        self.parked.owe_ended(ended);
        // `ended_slots()` and `bound` share the request table's slot numbering, so each set bit identifies the `bound` entry to check.
        let mut from = 0;
        while let Some(slot) = next_set(ended, from) {
            from = slot + 1;
            let Some(read) = self.bound[slot as usize].as_mut() else {
                continue;
            };
            #[cfg(test)]
            {
                self.pass_visits.0 += 1;
            }
            if !read.done && !read.cancelled && self.requests.get_is_ended(read.request) {
                read.cancelled = true;
                // A read already decided or a closed volume refuses; its Done or the close ends it.
                let _: Result<(), ControlRefusal> = self.volume.cancel_read(read.op);
            }
        }
    }

    /// Grants each read bound at a set bit of `wanting` the commands its request asks for, up to `1 + read_ahead`; a read answered `Exhausted` takes no further grants.
    fn grant(&mut self) {
        for (at, (kept, waiting)) in (self.kept_reads.iter_mut())
            .zip(self.volume.waiting_reads())
            .enumerate()
        {
            let mut left = *kept & !*waiting;
            *kept &= *waiting;
            while left != 0 {
                let op = at * 64 + left.trailing_zeros() as usize;
                left &= left - 1;
                if let Some(slot) = self.by_op[op] {
                    set_slot(&mut self.wanting, slot);
                    self.regrant = true;
                }
            }
        }
        #[cfg(test)]
        if cfg!(debug_assertions) && !self.poisoned {
            for (slot, read) in self.bound.iter().enumerate() {
                let wants = read.is_some_and(|read| {
                    !read.done
                        && !read.exhausted
                        && !slot_set(&self.kept_reads, read.op.slot)
                        && self.serve.wants_grant(&self.requests, read.request)
                });
                assert!(
                    !wants || self.wanting[slot / 64] >> (slot % 64) & 1 == 1,
                    "the read bound at slot {slot} wants a command and its bit is clear"
                );
            }
        }
        if !std::mem::take(&mut self.regrant) {
            return;
        }
        let Self {
            bound,
            wanting,
            kept_reads,
            requests,
            serve,
            volume,
            regrant,
            ..
        } = self;
        for (at, word) in wanting.iter_mut().enumerate() {
            let mut bits = *word;
            while bits != 0 {
                let bit = bits.isolate_lowest_one();
                bits ^= bit;
                let slot = at * 64 + bit.trailing_zeros() as usize;
                let mut open = false;
                if let Some(read) = bound[slot].as_mut() {
                    #[cfg(test)]
                    {
                        self.pass_visits.1 += 1;
                    }
                    while !read.done && !read.exhausted && serve.wants_grant(requests, read.request)
                    {
                        match volume.grant_read(read.op) {
                            Ok(Grant::Added) => requests.get_granted(read.request),
                            Ok(Grant::Exhausted) => read.exhausted = true,
                            Ok(Grant::Merged) | Err(_) => {
                                open = true;
                                break;
                            }
                        }
                    }
                    if open && slot_set(volume.waiting_reads(), read.op.slot) {
                        kept_reads[read.op.slot as usize / 64] |= 1 << (read.op.slot % 64);
                        open = false;
                    }
                }
                if open {
                    *regrant = true;
                } else {
                    *word ^= bit;
                }
            }
        }
    }

    /// Feeds the tick's verified events to the transfer core.
    fn deliver(&mut self, now_us: u64) {
        // The events drain in place, so the vector keeps the capacity the volume's tick needs even if a turn unwinds here.
        let Self {
            events,
            requests,
            serve,
            volume,
            bound,
            by_op,
            report,
            admission,
            regrant,
            wanting,
            ring,
            sessions,
            config,
            walks,
            seats,
            ..
        } = self;
        let endpoint = config.endpoint;
        let ring: &KeyRing = ring;
        for event in events.drain(..) {
            match event {
                ReadEvent::Chunk {
                    op,
                    info,
                    range,
                    chunk,
                } => {
                    let live = request_of(by_op, bound, op).filter(|id| {
                        *admission != Admission::Closed && !requests.get_is_ended(*id)
                    });
                    // The digests are cached under the request's session when it is the peer's active one; a frame of that request later travels under that session or none.
                    let session = live.and_then(|id| read_session(serve, requests, sessions, id));
                    let manifest = Manifest::from(&info);
                    if let Some((peer, nonces)) = session {
                        ring.with_data_hash(peer, endpoint, nonces, |hash| {
                            walks.seal(op, &range, manifest.total(), hash)
                        });
                    }
                    let taken = walks.take(op, &range, session);
                    match live {
                        Some(id) => {
                            let window_crcs = volume.chunk_crcs(&chunk);
                            serve.chunk(
                                requests,
                                id,
                                manifest,
                                ChunkInput {
                                    range,
                                    chunk,
                                    window_crcs,
                                    body_crcs: taken.body_crcs,
                                    digests: taken.digests,
                                    digest_valid: taken.whole,
                                },
                                now_us,
                            );
                            if bound[usize::from(id.slot())].is_some_and(|read| !read.exhausted) {
                                *regrant = true;
                                set_slot(wanting, id.slot());
                            }
                        }
                        None => report.discarded += 1,
                    }
                }
                ReadEvent::Done { op, info, status } => {
                    let Some(id) = request_of(by_op, bound, op) else {
                        continue;
                    };
                    if let Some(read) = bound[usize::from(id.slot())].as_mut() {
                        read.done = true;
                    }
                    if volume.read_drained(op) {
                        seats.delivered(id.slot());
                    }
                    // `info` is present once the first extent's header
                    // verified, so a key mismatch without it is the first
                    // extent's, a fingerprint's collision or another key's
                    // record there or the device answered the read from
                    // another extent, and one with it a later extent's.
                    let verified = info.is_some();
                    report.false_positives += u64::from(
                        status == ReadStatus::HeaderMismatch(HeaderMismatch::Key) && !verified,
                    );
                    if status == ReadStatus::Lost {
                        admission.lose();
                    }
                    let end = match (status, info) {
                        (ReadStatus::Complete, Some(info)) => {
                            ReadEnd::Complete(Manifest::from(&info))
                        }
                        (status, _) => ReadEnd::Failed(read_status(status, verified)),
                    };
                    serve.read_done(requests, id, end, now_us);
                }
            }
        }
        walks.forget_behind();
    }

    /// `send_replies` counts the `spent` ownership replies against both send limits and returns what the round left the batch. A reply whose send takes no frame and reports no error stays in its slot and costs its visit as a sent one does, and one refused as recovery due stays in its slot and ends the batch.
    fn send_replies(&mut self, spent: usize) -> ReplyRound {
        #[cfg(test)]
        {
            self.reply_rounds += 1;
        }
        // A precheck at the latest deadline sample; each reply below and each send of the transfer core is admitted on its own reading.
        let Some(token) = self.volume.serving_token().filter(|token| {
            self.volume
                .admit_authority_at_sample(
                    crate::failover::serving::Operation::Reply {
                        lineage: token.lineage,
                    },
                    Some(*token),
                )
                .is_ok()
        }) else {
            return ReplyRound::Refused;
        };
        let Self {
            ring,
            config,
            transport,
            crc,
            replies,
            waiting,
            reply_cursor,
            report,
            ..
        } = self;
        let mut budget = config.batch as usize - spent;
        // Control replies take at most half the turn's sends; a batch of at least two leaves the transfer core at least one.
        let mut control = (config.batch as usize / 2).saturating_sub(spent);
        if control == 0 {
            return ReplyRound::Left(budget, 0);
        }
        let peers = replies.len();
        let mut unvisited = *waiting;
        for step in 0..peers {
            if control == 0 || unvisited == 0 {
                break;
            }
            let at = (usize::from(*reply_cursor) + step) % peers;
            let Some(reply) = replies[at] else {
                continue;
            };
            unvisited -= 1;
            let Some(principal) = ring.principal(reply.peer) else {
                replies[at] = None;
                *waiting -= 1;
                continue;
            };
            let mut body = [0; super::ownership::ReadyBody::LEN];
            let body_len = match reply.kind {
                Kind::Ready if reply.tenure != Some(super::owner_view::tenure_of(token)) => None,
                Kind::Ready => super::ownership::ReadyBody {
                    caps: reply.caps,
                    shard: token.shard,
                    tenure: super::owner_view::tenure_of(token),
                }
                .encode()
                .inspect_err(|_| report.failed += 1)
                .ok()
                .map(|ready| {
                    body.copy_from_slice(&ready);
                    ready.len()
                }),
                _ => {
                    body[..super::frame::BOOTSTRAP_BODY_LEN].copy_from_slice(&reply.caps.body());
                    Some(super::frame::BOOTSTRAP_BODY_LEN)
                }
            };
            let Some(body_len) = body_len else {
                replies[at] = None;
                *waiting -= 1;
                continue;
            };
            let body = &body[..body_len];
            let (put_ahead, cut_ahead) = match reply.kind {
                Kind::Ready => (
                    config.put.stated_ahead(reply.caps.slots),
                    self.put.stated_cut(),
                ),
                _ => (0, 0),
            };
            let header = Header {
                put_ahead,
                cut_ahead,
                principal,
                key_epoch: ring.epoch(),
                owner_nonce: reply.owner_nonce,
                client_nonce: reply.client_nonce,
                sequence: reply.sequence,
                epoch: reply.epoch,
                datagram_len: body.len() as u32,
                ..header(reply.kind, 0, [0; 32])
            };
            if self
                .volume
                .admit_authority(
                    crate::failover::serving::Operation::Reply {
                        lineage: token.lineage,
                    },
                    Some(token),
                )
                .is_err()
            {
                // The next batch resumes at the denied reply, behind every visit this one charged.
                *reply_cursor = at as u16;
                return ReplyRound::Denied;
            }
            if grant_lost(&self.volume, &mut self.admission) {
                replies[at] = None;
                *waiting -= 1;
                // A dropped reply consumes one visit from the turn's control budget.
                control -= 1;
                continue;
            }
            let sent = transmit(
                *crc,
                ring,
                transport,
                config.endpoint,
                reply.peer,
                &header,
                [body, &[]],
            );
            sent.record(report);
            if sent == Sent::Due {
                // The refused reply stays in its slot, and the next bootstrap round starts at it.
                *reply_cursor = at as u16;
                return ReplyRound::Due;
            }
            // A reply of which the transport took no frame stays in its slot for a later poll. Its visit is charged as a sent reply's, so the round goes on and the turn's sends stay within the batch whatever the transport takes.
            if sent != Sent::Blocked {
                replies[at] = None;
                *waiting -= 1;
            }
            control -= 1;
            budget -= 1;
        }
        *reply_cursor = ((usize::from(*reply_cursor) + 1) % peers.max(1)) as u16;
        ReplyRound::Left(budget, control)
    }

    fn admits_reply(&self, token: crate::failover::serving::Token) -> bool {
        self.volume
            .admit_authority(
                crate::failover::serving::Operation::Reply {
                    lineage: token.lineage,
                },
                Some(token),
            )
            .is_ok()
    }
    fn claim<'v>(
        view: &'v super::owner_view::OwnerView,
        volume: &mut Volume<'s, 'a, P, D>,
        token: crate::failover::serving::Token,
    ) -> super::ownership::OwnershipBody<'v> {
        let (report, admitted) = volume.authority_claim(token);
        view.body(token, report, admitted)
    }
    /// With a serving token, returns the validity bits and report age in microseconds that an ownership reply would
    /// carry at call time. Otherwise returns `None`.
    #[cfg(test)]
    pub(crate) fn ownership_claim(&mut self) -> Option<(u8, u64)> {
        let token = self.volume.serving_token()?;
        let body = Self::claim(&self.ownership_view, &mut self.volume, token);
        Some((body.validity.bits(), body.report_age_us))
    }
    #[cfg(test)]
    pub(crate) fn claimed_report(&mut self) -> Option<crate::storage::AuthorityReport> {
        let token = self.volume.serving_token()?;
        Some(self.volume.authority_claim(token).0)
    }
    fn queue_ownership(&mut self, at: usize, reply: OwnershipReply) {
        debug_assert!(self.ownership[at].is_none());
        self.ownership[at] = Some(reply);
        self.ownership_queued[at / 64] |= 1 << (at % 64);
        self.ownership_waiting += 1;
    }
    fn take_ownership(&mut self, at: usize) -> Option<OwnershipReply> {
        let reply = self.ownership[at].take()?;
        self.ownership_queued[at / 64] &= !(1 << (at % 64));
        self.ownership_waiting -= 1;
        Some(reply)
    }
    /// Returns what this turn's ownership reply did with the turn's sends.
    fn send_ownership(&mut self, now_us: u64) -> OwnershipSend {
        if self.ownership_waiting == 0 {
            return OwnershipSend::Spent(0);
        }
        self.send_next_ownership(now_us)
    }
    /// The search and send behind [`send_ownership`](Self::send_ownership), cold and out of line to keep its `ownership_waiting` check small.
    #[cold]
    #[inline(never)]
    fn send_next_ownership(&mut self, now_us: u64) -> OwnershipSend {
        use OwnershipSend::{Denied, Due, Spent};
        let peers = self.ownership.len();
        let cursor = u32::from(self.ownership_cursor);
        let Some((at, pending)) = super::serve::next_set_wrapping(&self.ownership_queued, cursor)
            .and_then(|at| Some((at as usize, self.take_ownership(at as usize)?)))
        else {
            return Spent(0);
        };
        self.ownership_cursor = ((at + 1) % peers) as u16;
        let (mut header, binding) = pending;
        let peer = PeerId(at as u16);
        let Some(token) = self.volume.serving_token() else {
            return Spent(0);
        };
        if let Some(tenure) = binding {
            if super::owner_view::tenure_of(token) != tenure
                || self.sessions.tenure(peer) != Some(tenure)
            {
                return Spent(0);
            }
            if !self.admits_reply(token) {
                return Denied;
            }
        }
        let mut body = Self::claim(&self.ownership_view, &mut self.volume, token);
        body.tenure = binding.or(body.tenure);
        if binding.is_some() && !self.admits_reply(token) {
            return Denied;
        }
        if grant_lost(&self.volume, &mut self.admission) {
            return Spent(0);
        }
        // Dropping a bound reply on grant loss preserves the peer's next send sequence.
        if binding.is_some() {
            header.sequence = match self.sessions.next_sequence(peer) {
                Ok(sequence) => sequence,
                Err(SessionReject::Exhausted) => {
                    self.retire_spent(peer, now_us);
                    return Spent(0);
                }
                Err(_) => return Spent(0),
            };
        }
        let mut bytes = [0; super::ownership::OwnershipBody::FIXED_LEN
            + crate::failover::identity::MAX_VOLUME_LEN];
        let len = body.encoded_len();
        if body.encode(header.kind, &mut bytes[..len]).is_err() {
            self.report.failed += 1;
            return Spent(0);
        }
        header.key_epoch = self.ring.epoch();
        header.datagram_len = len as u32;
        let sent = transmit(
            self.crc,
            &self.ring,
            &mut self.transport,
            self.config.endpoint,
            peer,
            &header,
            [&bytes[..len], &[]],
        );
        sent.record(&mut self.report);
        // A bound reply that the transport refused as recovery due was not posted: the send sequence it took goes back to its session ahead of its return to the queue. One of which the transport took none with no error keeps its sequence spent.
        if sent == Sent::Due && binding.is_some() {
            self.sessions.give_back(peer, header.sequence);
        }
        if matches!(sent, Sent::Blocked | Sent::Due) {
            self.queue_ownership(at, pending);
        }
        if sent == Sent::Due {
            // The queue's next search starts at the refused reply.
            self.ownership_cursor = at as u16;
            Due
        } else {
            Spent(1)
        }
    }
    fn send_batch(&mut self, now_us: u64) {
        // A data-only turn gets the whole batch. Control precedence alternates across turns that schedule control replies.
        let data_leads = std::mem::take(&mut self.data_waits);
        let sent = self.report.sent;
        // Ownership and bootstrap replies share the control half of the batch; alternating precedence gives each class first access every other turn.
        self.ownership_leads ^= !data_leads;
        if self.waiting == 0 && self.ownership_waiting == 0 && self.serve.quiet() {
            return;
        }
        let mut control = 0;
        if self.ownership_leads && !data_leads {
            control = match self.send_ownership(now_us) {
                OwnershipSend::Spent(spent) => spent,
                OwnershipSend::Denied | OwnershipSend::Due => return,
            };
        }
        let round = if data_leads {
            ReplyRound::Left(self.config.batch as usize, 0)
        } else {
            self.send_replies(control)
        };
        let (mut budget, left) = match round {
            ReplyRound::Left(budget, left) => (budget, left),
            ReplyRound::Refused => {
                let admitted = self
                    .volume
                    .serving_token()
                    .is_some_and(|token| self.admits_reply(token));
                if !self.ownership_leads && !admitted {
                    let _ = self.send_ownership(now_us);
                }
                return;
            }
            ReplyRound::Denied | ReplyRound::Due => return,
        };
        if !self.ownership_leads && left > 0 {
            match self.send_ownership(now_us) {
                OwnershipSend::Spent(spent) => budget -= spent,
                OwnershipSend::Denied | OwnershipSend::Due => return,
            }
        }
        let control_took = self.report.sent != sent;
        let mut sender = Sender {
            volume: &self.volume,
            token: self.volume.serving_token(),
            crc: self.crc,
            ring: &self.ring,
            sessions: &mut self.sessions,
            endpoint: self.config.endpoint,
            transport: &mut self.transport,
            headers: &mut self.headers,
            exhausted: &mut self.exhausted,
            report: &mut self.report,
            denied: None,
        };
        #[cfg(test)]
        let marks = &mut self.staged_digests;
        let mut offered = false;
        let budget = budget.saturating_sub(self.answered);
        let taken = self
            .serve
            .poll(&mut self.requests, now_us, budget, |frames| {
                offered = true;
                #[cfg(test)]
                let frames = &mut super::owner_tests::Watched { frames, marks };
                sender.send(frames)
            });
        self.data_waits = control_took && offered && taken == 0;
        self.retire_exhausted(now_us);
    }

    /// A session a frame's sequence spent is gone; nothing it carried can complete, so its peer's requests retire with it.
    fn retire_exhausted(&mut self, now_us: u64) {
        for at in 0..self.exhausted.len() {
            self.retire_spent(self.exhausted[at], now_us);
        }
        self.exhausted.clear();
    }

    fn gets_wait(&self, end: usize) -> bool {
        self.scratch[..end]
            .iter()
            .flatten()
            .any(|lease| is_get(lease.bytes()))
    }

    /// The owner gives queued PUT results a send opportunity before processing the receive batch. Early replies use at most half the batch and count against the turn's remaining data-send budget.
    fn answer_ended(&mut self, now_us: u64) {
        let mut sender = Sender {
            volume: &self.volume,
            token: self.volume.serving_token(),
            crc: self.crc,
            ring: &self.ring,
            sessions: &mut self.sessions,
            endpoint: self.config.endpoint,
            transport: &mut self.transport,
            headers: &mut self.headers,
            exhausted: &mut self.exhausted,
            report: &mut self.report,
            denied: None,
        };
        let budget = self.config.batch as usize / 2;
        self.answered = (self.serve).poll_replies(&mut self.requests, now_us, budget, |frames| {
            sender.send(frames)
        });
        #[cfg(test)]
        if self.answered > 0 {
            step(Step::Answered);
        }
        self.retire_exhausted(now_us);
    }

    /// The CHALLENGE that waits for `peer`, where it names the peer's pending handshake by its epoch, its nonces and its caps.
    fn pending_challenge(&self, peer: PeerId) -> Option<Bootstrap> {
        self.replies[usize::from(peer.0)].filter(|reply| {
            let named = (
                reply.epoch,
                reply.owner_nonce,
                reply.client_nonce,
                reply.caps,
            );
            reply.kind == Kind::Challenge && self.sessions.pending(peer) == Some(named)
        })
    }

    /// Retires `peer` behind the end of its active session at a spent send sequence. A handshake the peer has pending is no part of that session, so the CHALLENGE that names it waits on, and so does an ownership reply bound to no tenure, which answers under no session. A READY and a reply bound to the tenure leave with the session.
    fn retire_spent(&mut self, peer: PeerId, now_us: u64) {
        let at = usize::from(peer.0);
        let challenge = self.pending_challenge(peer);
        let unbound = self.ownership[at].filter(|(_, binding)| binding.is_none());
        self.retire_peer(peer, now_us, None);
        if let Some(challenge) = challenge {
            self.reply(challenge);
        }
        if let Some(unbound) = unbound {
            self.queue_ownership(at, unbound);
        }
    }

    fn retire_peer(&mut self, peer: PeerId, now_us: u64, cause: Option<FillFailure>) {
        if self.replies[usize::from(peer.0)].take().is_some() {
            self.waiting -= 1;
        }
        self.take_ownership(usize::from(peer.0));
        self.serve.retire_peer(&mut self.requests, peer, now_us);
        // A retired peer's kept INVALIDATED answers leave with its reply ring.
        self.held.retire(peer);
        self.put.retire_peer(&mut self.requests, peer, cause);
        self.requests.retire(peer);
    }

    /// Streams `input` into the local fill `fill` through the owner's volume, returning the bytes it took; later polls drive its writes.
    ///
    /// # Errors
    ///
    /// `receive_fill` returns `ReceiveError::Revoked` before consuming input when the installed fencing's `Fencing::admits` returns `false` for `fill`. At a nonzero `write_join` it returns `ReceiveError::TableFull` before consuming input after a turn in which a remote PUT below its peer's share recorded a wait for a write command or for room in the turn. A remote PUT's wait for a receive-write buffer refuses no call. Otherwise, it follows [`WritableFill::receive`].
    /// `receive_fill` returns `ReceiveError::Closed` before consuming input during [`DrainStage::Mutations`]. The caller can retry the same input after [`Owner::resume`], unless a segment of the fill was in a run that the stop of mutations ended: that fill starts again.
    pub fn receive_fill(
        &mut self,
        fill: &mut WritableFill<'s, 'a, P>,
        input: &[u8],
        budget: &mut WorkBudget,
    ) -> Result<usize, ReceiveError> {
        if (self.coverage.as_ref())
            .is_some_and(|fencing| !fencing.admits(fill.key(), fill.version()))
        {
            return Err(ReceiveError::Revoked);
        }
        if self.draining() == Some(DrainStage::Mutations) {
            return Err(ReceiveError::Closed);
        }
        if self.volume.joins_writes() && self.put.waits_for_command() {
            return Err(ReceiveError::TableFull);
        }
        fill.receive(&mut self.volume, input, budget)
    }

    /// The write progress of the local fill `fill` on the owner's volume.
    pub fn fill_progress(&self, fill: &WritableFill<'s, 'a, P>) -> WriteProgress {
        fill.progress(&self.volume)
    }

    /// Publishes the local fill `fill` through the owner's volume, expiring at `expires_at_ticks`. With a fencing installed, the index insert follows a recheck that the coverage admits the fill's key and version, as a wire FILL's does.
    ///
    /// # Errors
    ///
    /// `publish_fill` aborts the supplied fill and returns `Closed` after [`Owner::close`], since an acknowledged close cuts off later publications, or during either [`DrainStage`]. Retrying an aborted fill after [`Owner::resume`] requires a fresh fill. Otherwise, `publish_fill` returns `Superseded` if `coverage` is `Some` and `Fencing::admits` rejects the fill's key and version; in all other cases it delegates to [`WritableFill::publish`].
    pub fn publish_fill(
        &mut self,
        fill: WritableFill<'s, 'a, P>,
        expires_at_ticks: u64,
        tries: usize,
        budget: &mut WorkBudget,
    ) -> Result<ExtentLease<'s, P>, FillPublishError> {
        let id = (fill.shard(), fill.serial());
        let closed = self.admission == Admission::Closed || self.draining().is_some();
        let covered = (self.coverage.as_ref())
            .is_some_and(|fencing| !fencing.admits(fill.key(), fill.version()));
        let published = if closed {
            fill.abort();
            Err(FillPublishError::Closed)
        } else if covered {
            fill.abort();
            Err(FillPublishError::Superseded)
        } else {
            fill.publish(&mut self.volume, expires_at_ticks, tries, budget)
        };
        // The departed fill's followers observe its terminal at their next visit.
        self.parked.departed(id);
        let lease = published?;
        self.published_locally = true;
        self.maintain_room = 0;
        self.call_for_maintenance();
        Ok(lease)
    }

    /// Invalidates `key`'s object in RAM; a read already running finishes with the version it acquired, and later GETs look the key up afresh. Coverage and its page writes belong to [`Owner::invalidate_interval`], [`Owner::cover_begin`], [`Owner::cover_commit`] and [`Owner::cover_answers`], which carry an INVALIDATE to its acknowledgment.
    ///
    /// # Errors
    ///
    /// After [`Owner::close`], when the volume is lost ([`Owner::lost`]), or during [`DrainStage::Mutations`], `invalidate` preserves the mapping and returns `Closed`. Otherwise, if the owner has refused mutations via [`Owner::refuse_mutations`], `invalidate` returns `Closed` if storage is closed, `Withdrawn` if the authority is `Withdrawn` or `Closed`, and `History` in all other cases. Otherwise, while readiness reads `Detached` or `Loading` and the attach restores bindings through a warm bootstrap, `invalidate` removes nothing and returns `Contended`: the load can still install and publish a restored binding of the key after the removal. In all remaining cases, including during [`DrainStage::Fills`], `invalidate` follows the contract of [`Storage::invalidate`](crate::storage::Storage::invalidate).
    /// With `mutations_refused` set, `invalidate` returns `Closed` if admission is `Closed` or the volume is lost ([`Owner::lost`]), `draining()` is `Some(DrainStage::Mutations)`, or storage is closed. Otherwise, `invalidate` returns `Withdrawn` if the authority is `Withdrawn` or `Closed`, and `History` in all other cases.
    pub fn invalidate(
        &mut self,
        key: &[u8; 32],
        tries: usize,
        budget: &mut WorkBudget,
    ) -> Result<Invalidation, InvalidateError> {
        self.remove(key, None, false, tries, budget)
    }

    /// Whether the attach can still install and publish a restored binding: readiness reads `Detached` or `Loading` and the attach restores bindings through a warm bootstrap. The load publishes over an earlier removal, so the owner acknowledges none in that time.
    fn may_restore(&self) -> bool {
        self.readiness().initializing() && self.volume.warms()
    }

    /// When both `coverage` and `interval` are present, `remove` preserves any resident or fill whose cache version [`Fencing::spares`] accepts for `(key, interval)`. `repeat` names the removal of a repeat of an acknowledged entry, which [`Fencing::spares`] judges by the written page as well.
    fn remove(
        &mut self,
        key: &[u8; 32],
        interval: Option<Interval>,
        repeat: bool,
        tries: usize,
        budget: &mut WorkBudget,
    ) -> Result<Invalidation, InvalidateError> {
        if self.volume.is_lost() {
            self.admission.lose();
        }
        if matches!(self.admission, Admission::Closed | Admission::Lost)
            || self.draining() == Some(DrainStage::Mutations)
        {
            return Err(InvalidateError::Closed);
        }
        if self.mutations_refused {
            use crate::failover::serving::State;
            if self.volume.storage().is_closed() {
                return Err(InvalidateError::Closed);
            }
            if matches!(
                self.volume.authority_state(),
                State::Withdrawn | State::Closed
            ) {
                return Err(InvalidateError::Withdrawn);
            }
            return Err(InvalidateError::History);
        }
        if self.may_restore() {
            return Err(InvalidateError::Contended);
        }
        let fencing = self.coverage.as_ref().zip(interval);
        let spares = |version| {
            fencing.is_some_and(|(fencing, interval)| {
                fencing.spares((*key, interval), repeat, version)
            })
        };
        let removed = (self.volume.storage()).invalidate_sparing(key, spares, tries, budget);
        if matches!(
            removed,
            Ok(Invalidation {
                revoked: Some(_),
                ..
            }) | Err(InvalidateError::History)
        ) {
            self.put.revoked();
        }
        let invalidation = removed?;
        self.call_for_maintenance();
        Ok(invalidation)
    }

    /// `refuse_mutations` sets `mutations_refused` for the rest of the tenure. [`Owner::invalidate`],
    /// [`Owner::invalidate_interval`] and a wire INVALIDATE then return `History` before any key removal or coverage
    /// hold. [`Owner::invalidate`] returns `Closed` when admission is closed or the owner is draining mutations.
    /// The serving duties latch it where the record leaves the tenure's journal no LSN, and the owner itself
    /// where a removal that an INVALIDATE waits on has no durable record and no pair (REMOVED-STAYS-OUT).
    pub(crate) fn refuse_mutations(&mut self) {
        if !self.mutations_refused {
            self.drop_held();
        }
        self.mutations_refused = true;
    }

    /// The installed fencing governs FILL admission and INVALIDATE writes for the tenure's coverage pages. Installation requires `PutReport::published` to be zero and `published_locally` to be false, placing it before the owner's first published wire PUT or local fill. Under a warm bootstrap the fencing's coverage must stay as the restart or takeover returned it, with no `hold`, `cover_begin` or `cover_page` before the warm load's `LoadComplete`: the warm source checks restored entries against the coverage as it stood then, and the owner keeps it so by refusing every coverage hold while the readiness reads `Detached` or `Loading`.
    ///
    /// # Errors
    ///
    /// The method returns `fencing` and leaves `self.coverage` unchanged when a fencing is already installed, `Fencing::coverage` is `None`, `Fencing::shard` or `Fencing::session` differs from the volume's tenure, `PutReport::published` is positive, or [`Owner::publish_fill`] has returned a lease. Retaining an installed fencing preserves the entries held by its coverage.
    pub fn install_coverage(&mut self, fencing: Fencing) -> Result<(), Box<Fencing>> {
        let published = self.published_locally || self.put.report().published > 0;
        if self.coverage.is_some()
            || fencing.coverage().is_none()
            || fencing.shard() != self.volume.tenure().shard()
            || fencing.session() != self.volume.tenure_session()
            || published
        {
            return Err(Box::new(fencing));
        }
        self.coverage = Some(fencing);
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn coverage_mut(&mut self) -> Option<&mut Fencing> {
        self.coverage.as_mut()
    }

    pub(crate) fn tenure(&self) -> &crate::storage::Session {
        self.volume.tenure()
    }

    pub(crate) fn covered(&self) -> bool {
        (self.coverage.as_ref()).is_some_and(|fencing| fencing.coverage().is_some())
    }

    pub(crate) fn start_bytes(&self) -> Option<usize> {
        let peers = u16::try_from(self.ownership.len()).ok()?;
        let owner = Self::charges(&self.config, &self.volume, peers)?.total()?;
        owner
            .checked_add(self.hit_queues)?
            .checked_add(self.checks_beyond)
    }

    pub(crate) fn granted_queue(&self) -> u32 {
        self.volume.granted_queue()
    }

    pub(crate) fn admit_reserving(
        &self,
        next: &crate::storage::NextStart<'_>,
    ) -> Result<(), crate::storage::StartRefusal> {
        self.volume.admit_reserving(next)
    }

    pub(crate) fn admit_restart(
        &self,
        next: &crate::storage::NextStart<'_>,
        record: &crate::failover::records::ShardRecord,
    ) -> Result<(), crate::storage::StartRefusal> {
        use crate::storage::StartRefusal;
        if let Some(grown) = self.volume.device_notes().grown {
            return Err(StartRefusal::Grown(grown));
        }
        let named = (record.pages.get(), u64::from(record.page_cap.get()));
        let fenced = (self.coverage.as_ref()).map(Fencing::page_shape);
        if let Some(serving) = fenced.filter(|serving| *serving != named) {
            return Err(StartRefusal::Pages {
                serving,
                record: named,
            });
        }
        let serving = (self.coverage.as_ref()).map(Fencing::interval_bound);
        if let Some(serving) = serving.filter(|serving| next.intervals.max(1) < *serving) {
            return Err(StartRefusal::Plan(crate::storage::PlanShort {
                member: crate::storage::PlanMember::Intervals,
                serving: serving as u64,
                next: next.intervals.max(1) as u64,
            }));
        }
        if next.storage.reader_limit == 0 {
            let limit = crate::storage::RegisterError::ReaderLimit;
            return Err(StartRefusal::Register(limit));
        }
        (self.volume).admit_restart(next, record, self.covered())
    }

    pub(crate) fn count_members(
        &self,
        count: &mut crate::storage::MemberCount,
    ) -> crate::storage::Counted {
        self.volume.count_members(count)
    }

    pub(crate) fn warm_read(
        &mut self,
        _keeper: &crate::host::serve::Keeper,
    ) -> &mut Option<crate::storage::store::Read<crate::failover::records::ShardRecord>> {
        &mut self.warm_read
    }

    pub(crate) fn storage(&self) -> &'s crate::storage::Storage<P> {
        self.volume.storage()
    }

    pub(crate) fn certified(&self) -> Option<crate::storage::LoadedEnds> {
        self.volume.certified()
    }

    pub(crate) fn tenure_writes(&self) -> crate::failover::planned::Writes {
        self.volume.tenure_writes()
    }

    pub(crate) fn pass_run(&self) -> u32 {
        self.volume.pass_run()
    }

    pub(crate) fn unit_share_holds(&mut self, units: u32) -> bool {
        self.volume.unit_share_holds(units)
    }

    pub(crate) fn joins_runs(&self) -> bool {
        self.volume.joins_runs()
    }

    pub(crate) fn unit_write_fills(&self) -> bool {
        self.volume.unit_write_fills()
    }

    pub(crate) fn price_units(&mut self, price: Option<(u64, u64)>, paired: bool) {
        self.volume.price_units(price, paired);
    }

    #[cfg(test)]
    pub(crate) fn journal_block_charge(&self) -> u64 {
        self.volume.journal_block_charge()
    }

    pub(crate) fn unit_share_span(&self, units: u64, journal: (u64, u64)) -> u64 {
        self.volume.unit_share_span(units, journal)
    }

    pub(crate) fn stage_unit_run(
        &mut self,
        held: impl Into<UnitTerms>,
        staged: &mut StagedCheckpoint,
        (unit, count): (u32, u32),
    ) -> Result<(), UnitRefused> {
        self.unit_open()?;
        self.volume.stage_unit_run(held, staged, (unit, count))
    }

    pub(crate) fn stage_unit_read_run(
        &mut self,
        held: impl Into<UnitTerms>,
        (slot, unit): (u32, u32),
        count: u32,
    ) -> Result<(), UnitRefused> {
        self.unit_open()?;
        self.volume.stage_unit_read_run(held, (slot, unit), count)
    }

    #[cfg(test)]
    pub(crate) fn stage_unit_write(
        &mut self,
        possible: &PossiblyNamed,
        staged: &mut StagedCheckpoint,
        unit: u32,
    ) -> Result<(), UnitRefused> {
        self.stage_unit_run(possible, staged, (unit, 1))
    }

    #[cfg(test)]
    pub(crate) fn stage_unit_read(
        &mut self,
        possible: &PossiblyNamed,
        (slot, unit): (u32, u32),
    ) -> Result<(), UnitRefused> {
        self.stage_unit_read_run(possible, (slot, unit), 1)
    }

    /// The result of the unit command that starts at unit `first`, once it ended, with a read-back of `staged`'s
    /// slot recorded in `staged`.
    pub(crate) fn take_unit_at(
        &mut self,
        staged: &mut StagedCheckpoint,
        first: u32,
    ) -> Option<UnitDone> {
        self.volume.take_unit_at(staged, first)
    }

    #[cfg(test)]
    pub(crate) fn take_unit_for(&mut self, staged: &mut StagedCheckpoint) -> Option<UnitDone> {
        self.volume.take_unit_for(staged)
    }

    /// Dispatches a capture pass's whole-cut encode to the volume's recovery helpers, as the volume's `encode`.
    ///
    /// # Errors
    ///
    /// `encode`, undispatched, after a turn unwound or the owner closed; otherwise as the volume's method.
    pub(crate) fn encode(&mut self, encode: Encode) -> Result<(), Box<Encode>> {
        if self.unit_open().is_err() {
            return Err(Box::new(encode));
        }
        self.volume.encode(encode)
    }

    /// Returns `true` if the volume's capture pool accepts the job of freeing `leftovers` off the owner thread.
    pub(crate) fn discard(&mut self, leftovers: Units) -> bool {
        self.volume.discard(leftovers)
    }

    /// Returns `true` once every discard the volume's capture pool accepted has completed.
    pub(crate) fn discarded(&mut self) -> bool {
        self.volume.discarded()
    }

    /// The last encode's terminal once it landed; `Err` when the job panicked.
    pub(crate) fn take_encoded(&mut self) -> Option<Result<Encoded, Panicked>> {
        self.volume.take_encoded()
    }

    /// Releases the terminals a parked test pool of the volume holds.
    #[cfg(test)]
    pub(crate) fn release_parked(&mut self) {
        self.volume.release_parked();
    }

    /// Whether the owner's volume admits `layout` for its checkpoint and suffix writes, as the volume's
    /// `admits_layout`.
    pub(crate) fn admits_layout(&self, layout: &crate::failover::records::Layout) -> bool {
        self.volume.admits_layout(layout)
    }

    /// Admits a capture pass's unit command or encode: no turn unwound and the owner is not closed.
    fn unit_open(&mut self) -> Result<(), UnitRefused> {
        self.observe_unwind();
        if self.poisoned || self.admission == Admission::Closed {
            return Err(UnitRefused::Unadmitted);
        }
        Ok(())
    }

    pub(crate) fn warm_layout(&self) -> Option<crate::failover::records::Layout> {
        self.volume.warm_layout()
    }

    /// INVALIDATE(`key`, `interval`) removes `key`'s object and revokes its current attempt, each unless [`Fencing::spares`] accepts its version, a version above the interval's high end that the coverage with the interval held admits and, for a repeat of an acknowledged entry, the written page: one above the high end that the page value of the tenure's acknowledged write does not exclude. It then holds the entry in the tenure's coverage to block FILL admission for versions in `interval`. Removal and coverage installation form one exclusive operation. [`Owner::cover_answers`] acknowledges the held entry once [`Owner::cover_commit`] ended it. Where the removal ended an object that only its record keeps out of a later start, the entry joins a page write behind that record's durable block (REMOVED-STAYS-OUT).
    ///
    /// # Errors
    ///
    /// `invalidate_interval` returns `Closed` when `mutation_open` fails after unwind observation, `Withdrawn` for absent or withdrawn fencing and for a serving authority in `Withdrawn` or `Closed`, and `Contended` when the pairs queued and the INVALIDATED answers kept for a full reply ring together number `INVALIDATIONS` and the pair is new, or while readiness reads `Detached` or `Loading` and the attach restores bindings through a warm bootstrap, which can still install and publish a restored binding of the key after the removal. It returns `History` after [`Owner::refuse_mutations`], whatever the two lists hold, and it propagates removal errors. Errors preserve coverage and queued pairs. If the entry already has a queued pair, the method returns `Ok(None)` and preserves the earlier removal.
    pub fn invalidate_interval(
        &mut self,
        key: &[u8; 32],
        interval: Interval,
        tries: usize,
        budget: &mut WorkBudget,
    ) -> Result<Option<Invalidation>, InvalidateError> {
        self.observe_unwind();
        self.mutation_open().map_err(|_| InvalidateError::Closed)?;
        self.hold_invalidation(None, (*key, interval), tries, budget)
    }

    /// `held_invalidations` counts pairs awaiting acknowledgment after removal.
    pub(crate) fn held_invalidations(&self) -> usize {
        self.held.waiting()
    }

    #[cfg(test)]
    pub(crate) fn unremoved_invalidations(&self) -> usize {
        self.held.unremoved()
    }

    /// The kept INVALIDATED answers, in the order the owner offers them.
    #[cfg(test)]
    pub(super) fn kept_invalidated(&self) -> Vec<(Asker, CoverageEntry)> {
        self.held.kept()
    }

    fn hold_invalidation(
        &mut self,
        asker: Option<Asker>,
        entry: CoverageEntry,
        tries: usize,
        budget: &mut WorkBudget,
    ) -> Result<Option<Invalidation>, InvalidateError> {
        let Some((pages, coverage)) = (self.coverage.as_ref())
            .and_then(|fencing| Some((fencing.pages(), fencing.coverage()?)))
        else {
            return Err(InvalidateError::Withdrawn);
        };
        if matches!(
            self.volume.authority_state(),
            crate::failover::serving::State::Withdrawn | crate::failover::serving::State::Closed
        ) {
            return Err(InvalidateError::Withdrawn);
        }
        if self.may_restore() {
            return Err(InvalidateError::Contended);
        }
        if self.mutations_refused {
            self.report.invalidations_unrecorded += 1;
            return Err(InvalidateError::History);
        }
        let session = |asker: Option<Asker>| asker.map(|asker| (asker.peer, asker.epoch));
        let joins = |held: &Pair| {
            held.entry == entry
                && (asker.is_none()
                    || held.asker.is_none()
                    || session(held.asker) == session(asker))
        };
        // A wire asker joins the row of its own session ahead of a row under no asker, so no session holds two rows of one entry.
        let own = |held: &Pair| asker.is_some() && joins(held) && held.asker.is_some();
        let page = page_of(&entry.0, pages);
        // HELD-COVERED: The coverage must cover `entry.1.low()` for `entry.0` whenever `held.entry == entry`.
        let covered = coverage.covers(&entry.0, entry.1.low());
        let at = if covered {
            #[cfg(test)]
            super::owner_repeat_tests::HELD_SCANS.with(|scans| scans.set(scans.get() + 1));
            (self.held.find(page, own)).or_else(|| self.held.find(page, joins))
        } else {
            None
        };
        if let Some(held) = at.map(|at| self.held.at(at)) {
            // Datagrams reorder, so the owner answers the same-session INVALIDATE for an entry with the highest session sequence; a wire asker also takes a local row's slot.
            if asker.map(|asker| asker.sequence) > held.asker.map(|held| held.sequence) {
                held.asker = asker;
            }
            return Ok(None);
        }
        // COMMITTED-REPEAT: An acknowledged page write in this tenure satisfies an unmatched wire INVALIDATE when `acknowledged_blocks(entry)` returns true.
        let twin = (covered.then(|| self.held.find(page, |held| held.entry == entry))).flatten();
        let repeat = asker.filter(|_| covered && twin.is_none()).filter(|_| {
            let blocked =
                (self.coverage.as_ref()).is_some_and(|fencing| fencing.acknowledged_blocks(entry));
            #[cfg(test)]
            let blocked = blocked || {
                use super::owner_drain_tests::{Plant, planted};
                let coverage = self.coverage.as_ref().and_then(Fencing::coverage);
                planted(Plant::RepeatFromCoverage)
                    && coverage.is_some_and(|held| held.covers(&entry.0, entry.1.low()))
            };
            blocked
        });
        // A repeat needs a slot only if the asker's reply ring is full or its removal waits.
        let full = self.held.len() >= INVALIDATIONS;
        if full && repeat.is_none_or(|asker| self.serve.replies_full(asker.peer)) {
            self.report.invalidations_full += 1;
            return Err(InvalidateError::Contended);
        }
        let awaited = self.volume.storage().awaits_open();
        let mut waits = false;
        let removal = if twin.is_some() {
            None
        } else {
            match self.remove(&entry.0, Some(entry.1), repeat.is_some(), tries, budget) {
                Ok(removed) => Some(removed),
                Err(InvalidateError::History)
                    if asker.is_some()
                        && !full
                        && (awaited || self.volume.storage().awaits_open()) =>
                {
                    waits = true;
                    None
                }
                Err(error) => {
                    if error == InvalidateError::History {
                        self.report.invalidations_unrecorded += 1;
                    }
                    return Err(error);
                }
            }
        };
        // COMMITTED-REPEAT answers a repeat in the call that takes its frame, whatever its removal ended: REMOVED-STAYS-OUT holds the removals of every other INVALIDATE.
        if let Some(asker) = repeat.filter(|_| !waits) {
            if !self.serve.queue_invalidated(asker, entry) {
                self.held.keep_repeat(asker, entry);
            }
            return Ok(removal);
        }
        let awaited = (removal.as_ref()).and_then(|removal| self.awaited(&entry, removal));
        let fencing = (self.coverage.as_mut())
            .expect("the first guard returns Withdrawn while no fencing is installed");
        fencing.hold(entry);
        let awaits = match awaited {
            Some(position) => Awaits::Record(position),
            None if waits => Awaits::Removal,
            None => Awaits::Nothing,
        };
        self.held.hold(page, entry, asker, twin, awaits);
        Ok(removal)
    }

    /// REMOVED-STAYS-OUT: the position of the REMOVE record whose durable block the answer to `entry` waits for behind `removal`, the removal the owner ran for it. `None` where the removal appended no record; where the removed object has the entry's key at version 0 or at a version inside its interval, which each page value that ends the entry excludes; and where the page value that the tenure's acknowledged write or fence set already excludes the object's stored key and version ([`Fencing::acknowledged_excludes`]), the rule a warm load applies. Every other removed object is one that only its record keeps out of a later start: a nonzero version outside the interval, or the object of another key under the same fingerprint.
    fn awaited(&self, (key, interval): &CoverageEntry, removal: &Invalidation) -> Option<u64> {
        let left = removal.recorded?;
        let named = left.key == *key
            && (left.version == CacheVersion(0) || interval.contains(left.version));
        let excluded = named
            || (self.coverage.as_ref())
                .is_some_and(|fencing| fencing.acknowledged_excludes(&left.key, left.version));
        (!excluded).then_some(left.position)
    }

    /// Drops every pair held on a page, unacknowledged. A dropped pair that waited for its removal's record leaves an object out of memory that a later start can still read, and a repeat of its INVALIDATE would find nothing resident, so from then on the tenure acknowledges no INVALIDATE (REMOVED-STAYS-OUT).
    fn drop_waiting(&mut self) {
        if self.held.drop_waiting() {
            self.mutations_refused = true;
        }
    }

    /// When `changes_open()` returns `true` and `storage.awaits_open()` returns `false`, `remove_waiting` visits up to
    /// [`ANSWERS_A_TURN`] held entries that await their removal or, behind it, the durable block of its REMOVE record
    /// (REMOVED-STAYS-OUT). For an entry that awaits its removal it calls `remove`. If `remove` returns `Contended`,
    /// or `History` while `storage.suffix_short()` returns `None` or `Some(Some(_))`, the pair waits for a later
    /// turn. Any other error ends the pair unacknowledged. A removal that [`Owner::awaited`] gives a record's position
    /// for leaves the pair waiting for that record; every other removal makes it writable. For an entry that awaits a
    /// record it reads [`Storage::recording`](crate::storage::Storage::recording), which sends the block ahead of its
    /// flush interval: a durable block makes the pair writable, so its page write follows the record, a pending one
    /// leaves it for a later turn, and a block that can never become durable ends the tenure's INVALIDATE
    /// acknowledgments through [`Owner::refuse_mutations`], which drops every held pair unacknowledged.
    #[cold]
    #[inline(never)]
    fn remove_waiting(&mut self) {
        let storage = self.volume.storage();
        if !self.changes_open() || storage.awaits_open() {
            return;
        }
        let (tries, work) = (self.config.put.publish_tries, self.config.put.publish_work);
        let mut at = 0;
        for _ in 0..ANSWERS_A_TURN {
            let Some(((key, interval), count)) = self.held.unremoved_at(at) else {
                return;
            };
            if let Some(position) = self.held.record_at(at) {
                match storage.recording(position) {
                    Recording::Durable => self.held.end_unremoved((at, count), true),
                    Recording::Pending => at += count,
                    Recording::Lost => {
                        self.report.invalidations_unrecorded += 1;
                        self.refuse_mutations();
                        return;
                    }
                }
                continue;
            }
            match self.remove(
                &key,
                Some(interval),
                false,
                tries,
                &mut WorkBudget::new(work),
            ) {
                Ok(removed) => match self.awaited(&(key, interval), &removed) {
                    Some(position) => {
                        self.held.await_record(at, position);
                        at += count;
                    }
                    None => self.held.end_unremoved((at, count), true),
                },
                Err(InvalidateError::Contended) => at += count,
                Err(InvalidateError::History) if storage.suffix_short() != Some(None) => return,
                Err(error) => {
                    if error == InvalidateError::History {
                        self.report.invalidations_unrecorded += 1;
                    }
                    self.held.end_unremoved((at, count), false);
                }
            }
        }
    }

    /// The owner interprets the allocation and offset fields as the interval endpoints and declines inverted intervals. For an unmatched INVALIDATE that [`Fencing::acknowledged_blocks`] recognizes as a repeat, the owner runs the removal of [`Owner::invalidate_interval`] and queues INVALIDATED in the same call, retaining `(asker, entry)` in `kept` if the asker's reply ring is full. Otherwise, the owner tracks the interval as in [`Owner::invalidate_interval`]. When [`Owner::cover_answers`] acknowledges the interval, the owner queues INVALIDATED for the active session or retains the reply if the ring is full.
    fn take_invalidate(&mut self, session: Admitted, header: &Header) -> bool {
        let (low, high) = (CacheVersion(header.allocation), CacheVersion(header.offset));
        let Some(interval) = Interval::new(low, high) else {
            return false;
        };
        let (tries, mut budget) = (
            self.config.put.publish_tries,
            WorkBudget::new(self.config.put.publish_work),
        );
        let asker = Some(Asker {
            peer: session.peer,
            epoch: session.epoch,
            request: header.request,
            sequence: header.sequence,
        });
        (self.hold_invalidation(asker, (header.key, interval), tries, &mut budget)).is_ok()
    }

    /// `cover_pending` runs [`Owner::cover_begin`] and [`Owner::cover_end`] synchronously for each held page while borrowing the owner. It appends entries covered by acknowledged page writes to `acknowledged`, queues INVALIDATED for each covered wire INVALIDATE whose asker's session is active, or keeps it where that asker's reply ring is full, and retains for the next call the unresolved entries and each held entry its page's write did not carry. Before any store call, it retains all held entries and returns when `mutation_open` succeeds and authority is `PreBoundary` or `Recovering`; it discards all held entries when `mutation_open` fails or authority is `Withdrawn` or `Closed`. An observed newer fence or store regression withdraws the owner's serving authority at `now_us` before return. A page write still in flight from [`Owner::cover_begin`] is abandoned first: its entries stay held for this call's writes, and its reply, should one reach [`Owner::cover_end`], acknowledges nothing.
    ///
    /// # Errors
    ///
    /// The fencing's withdrawal, which drops every held entry unacknowledged.
    #[cfg(test)]
    pub fn cover_pending<S: Store, L: WatermarkLog>(
        &mut self,
        client: &mut Client<S, L>,
        acknowledged: &mut Vec<CoverageEntry>,
        now_us: u64,
    ) -> Result<(), Withdraw> {
        self.held.land_all();
        let mut after = None;
        while let Some(mut request) = self.cover_begin(after, now_us)? {
            after = Some(request.page());
            while let Cover::Next(next) =
                self.cover_end(request.run(client), acknowledged, now_us)?
            {
                request = next;
            }
            while self.held.owes() {
                self.cover_answers(acknowledged);
            }
        }
        Ok(())
    }

    #[inline]
    pub fn cover_waits(&self) -> bool {
        self.held.covers()
    }

    /// After unwind observation, coverage page writes can proceed when `mutation_open` succeeds, `mutations_refused` is clear, and authority is `Serving`. A failed `mutation_open`, a set `mutations_refused` latch, or `Withdrawn` or `Closed` authority discards all held entries unacknowledged. Otherwise, `PreBoundary` and `Recovering` retain held entries. A `false` result ends any in-flight page write without acknowledgement; the caller drops any follow-up request for that write.
    pub fn cover_open(&mut self) -> bool {
        self.observe_unwind();
        self.changes_open()
    }

    fn changes_open(&mut self) -> bool {
        use crate::failover::serving::State;
        #[cfg(test)]
        if super::owner_drain_tests::gate_read_loses() {
            self.admission.lose();
        }
        let open = self.mutation_open().is_ok() && !self.mutations_refused;
        match self.volume.authority_state() {
            State::Serving if open => return true,
            State::PreBoundary | State::Recovering if open => {}
            _ => self.drop_waiting(),
        }
        self.held.land_all();
        false
    }

    /// Callers may issue a saved request only while [`Owner::cover_continues`] returns `true` for that request.
    pub fn cover_continues(&mut self, request: &PageRequest) -> bool {
        self.cover_open()
            && self.held.flying(request.page())
            && (self.coverage.as_ref()).is_some_and(|fencing| fencing.awaits(request))
    }

    /// Starts the coverage page write of the first held page above `after`, in page order, and returns its request; the caller runs it on the shard's store client and passes the reply to [`Owner::cover_commit`], then each `Cover::Next` request in turn, until the step ends. At most one write per page is in flight: from the returned request until [`Owner::cover_commit`] ends its step, `cover_begin` passes over that page and starts the write of the next held page with no write in flight, so the writes of several pages are in flight together. Its entries are those held on the page behind their removal when it starts, in the order they were held, up to the first one behind 64 whose key the write already carries; the page's other held entries, and an entry held on the page later, wait for a later write or for this write's commit of a saturated page. The write's entries, hull and saturation enter the coverage before the call returns (COVER-BEFORE-SUBMIT).
    ///
    /// `Ok(None)` when [`Owner::cover_open`] is `false`, no held page without a write in flight lies above `after`, no fencing is installed, or the fencing has a page unfenced, which issues no request.
    ///
    /// # Errors
    ///
    /// The fencing's latched withdrawal, which discards every held entry unacknowledged; a newer fence or store regression also withdraws the owner's serving authority at `now_us`.
    pub fn cover_begin(
        &mut self,
        after: Option<u16>,
        now_us: u64,
    ) -> Result<Option<PageRequest>, Withdraw> {
        self.cover_begin_past(after, &[], now_us)
    }

    /// `cover_begin_past` applies [`Owner::cover_begin`]'s selection rules with pages in `waiting` treated as having writes in flight.
    ///
    /// # Errors
    ///
    /// `cover_begin_past` returns the same errors as [`Owner::cover_begin`].
    pub fn cover_begin_past(
        &mut self,
        after: Option<u16>,
        waiting: &[u16],
        now_us: u64,
    ) -> Result<Option<PageRequest>, Withdraw> {
        if !self.cover_open() {
            return Ok(None);
        }
        let Some(fencing) = self.coverage.as_mut() else {
            return Ok(None);
        };
        #[cfg(test)]
        super::owner_drain_tests::COVER_SCANS.with(|scans| scans.set(scans.get() + 1));
        let Some(page) = self.held.next_page(after, waiting) else {
            return Ok(None);
        };
        let (entries, count) = self.held.carry(page);
        match fencing.cover_begin(entries) {
            Ok(Some(request)) => {
                self.held.fly(page, count);
                Ok(Some(request))
            }
            Ok(None) => Ok(None),
            Err(withdraw) => Err(self.withdraw_coverage(withdraw, now_us)),
        }
    }

    /// Starts a read of coverage page `page` and returns its request. [`Owner::cover_end`] takes the reply: a read
    /// value becomes the page's next write basis ([`Cover::Rebased`]), and the page's held entries stay held.
    ///
    /// `Ok(None)` when [`Owner::cover_open`] is `false`, no fencing is installed, `page` holds no entry, or `page`
    /// has a request in flight.
    ///
    /// # Errors
    ///
    /// The errors of [`Owner::cover_begin`].
    pub fn cover_reread(
        &mut self,
        page: u16,
        now_us: u64,
    ) -> Result<Option<PageRequest>, Withdraw> {
        if !self.cover_open() {
            return Ok(None);
        }
        let Some(fencing) = self.coverage.as_mut() else {
            return Ok(None);
        };
        if self.held.next_page(page.checked_sub(1), &[]) != Some(page) {
            return Ok(None);
        }
        match fencing.cover_reread(page) {
            Ok(Some(request)) => {
                self.held.fly(page, 0);
                Ok(Some(request))
            }
            Ok(None) => Ok(None),
            Err(withdraw) => Err(self.withdraw_coverage(withdraw, now_us)),
        }
    }

    /// Applies `reply`, the store's reply to the last request of the write [`Owner::cover_begin`] started, and returns the fencing's decision. `Cover::Next` continues the same write with its next request, returned only while the write is in flight and [`Owner::cover_open`] holds; otherwise the write ends as `Cover::Unresolved` and the continuation is dropped, so no store request leaves the owner after its authority ended. A caller that defers a returned request issues it only while [`Owner::cover_continues`] holds. `Cover::Unresolved`, `Cover::Throttled` and `Cover::Rebased` end the write with its entries still held for a later write, discarded instead when [`Owner::cover_open`] is then `false` under a terminal state. `Cover::Done` reports the write's acknowledged commit, which the fencing adopts: if [`Owner::cover_open`] is then `true`, every held entry the write carried, and every entry held on the write's page behind its removal when the committed value is saturated, is ended, once per write however many sessions held it. The call then answers up to 256 ended entries in the order they ended, appended to `acknowledged` with INVALIDATED queued for each wire asker, a later asker of such an entry included, and later calls answer the rest; otherwise nothing is acknowledged. So `Done` alone does not mean an entry was acknowledged: the entries appended to `acknowledged` are the acknowledgment. An INVALIDATED its asker's full reply ring refuses is kept while the asker's session is its peer's active one, in the order offered, and each poll offers it again behind its send until a ring takes it or its peer is retired; a refused INVALIDATED of a session that ended while its pair was held is not kept.
    ///
    /// # Errors
    ///
    /// `Withdraw::Unpaired`, with nothing applied and the write still in flight, when `reply` answers no request the fencing awaits. Any other withdrawal ends the write and discards every held entry unacknowledged; a newer fence or store regression also withdraws the owner's serving authority at `now_us`.
    #[cfg(test)]
    pub fn cover_end(
        &mut self,
        reply: PageReply,
        acknowledged: &mut Vec<CoverageEntry>,
        now_us: u64,
    ) -> Result<Cover, Withdraw> {
        let ended = self.cover_commit(reply, now_us)?;
        self.cover_answers(acknowledged);
        Ok(ended)
    }

    /// [`Owner::cover_commit`] ends a held INVALIDATE entry only when it applies a successful reply for a write that carried the entry or committed its page as saturated.
    pub(crate) fn cover_commit(
        &mut self,
        reply: PageReply,
        now_us: u64,
    ) -> Result<Cover, Withdraw> {
        let page = reply.page();
        let Some(fencing) = self.coverage.as_mut() else {
            self.held.land_all();
            return Ok(Cover::Unresolved);
        };
        let ended = match fencing.cover_end(reply) {
            Err(Withdraw::Unpaired) => return Err(Withdraw::Unpaired),
            Ok(Cover::Next(next)) if self.cover_continues(&next) => {
                return Ok(Cover::Next(next));
            }
            // A continuation the gate refuses ends the write with nothing acknowledged.
            Ok(Cover::Next(_)) => Ok(Cover::Unresolved),
            ended => ended,
        };
        match ended {
            Ok(Cover::Done) => {}
            Ok(cover) => {
                self.held.land(page);
                self.cover_open();
                return Ok(cover);
            }
            Err(withdraw) => return Err(self.withdraw_coverage(withdraw, now_us)),
        }
        if !self.cover_open() {
            return Ok(Cover::Done);
        }
        // A saturated page blocks every key on it, so its commit covers every entry held on the page behind its removal.
        let saturated = (self.coverage.as_ref())
            .and_then(|fencing| fencing.known(page))
            .is_some_and(|read| read.value().saturated);
        #[cfg(test)]
        let saturated = saturated && {
            use super::owner_drain_tests::{Plant, planted};
            !planted(Plant::SaturatedRowsHeld)
        };
        self.held.commit(page, saturated);
        Ok(Cover::Done)
    }

    /// Queuing INVALIDATED acknowledges an INVALIDATE from a wire asker whose session is its peer's active session.
    pub(crate) fn cover_answers(&mut self, acknowledged: &mut Vec<CoverageEntry>) {
        for _ in 0..ANSWERS_A_TURN {
            let Some((place, pair)) = self.held.next_ended() else {
                return;
            };
            #[cfg(test)]
            super::owner_drain_tests::ROWS_ENDED.with(|rows| rows.set(rows.get() + 1));
            let entry = pair.entry;
            // The send round discards INVALIDATED replies for stale epochs, so the epoch check preserves ring capacity for the peer's active session.
            let asker = pair.asker.filter(|asker| {
                (self.sessions.active(asker.peer)).is_some_and(|live| live.epoch == asker.epoch)
            });
            if !pair.repeats {
                acknowledged.push(entry);
            }
            let refused = asker.filter(|&asker| {
                let taken = self.serve.queue_invalidated(asker, entry);
                #[cfg(test)]
                let taken = taken || {
                    use super::owner_drain_tests::{Plant, planted};
                    planted(Plant::RefusedAnswerDropped)
                };
                !taken
            });
            match refused {
                Some(asker) => self.held.keep(place, asker.peer),
                None => self.held.release(place),
            }
        }
    }

    /// The owner retries each peer's kept INVALIDATED answers on that peer's reply ring in their original offer order.
    fn offer_kept(&mut self) {
        let serve = &mut self.serve;
        self.held
            .offer(|asker, entry| serve.queue_invalidated(asker, entry));
    }

    fn withdraw_coverage(&mut self, withdraw: Withdraw, now_us: u64) -> Withdraw {
        self.drop_waiting();
        self.held.land_all();
        self.withdrawal_event(withdraw, now_us);
        withdraw
    }

    fn withdrawal_event(&mut self, withdraw: Withdraw, now_us: u64) {
        use crate::failover::serving::{Cause, Event};
        let cause = match withdraw {
            Withdraw::NewerFence { page, fence } => reported!(Cause::NewerFence { page, fence }),
            Withdraw::Store(StoreError::Regression(_)) => Some(Cause::Regression),
            _ => None,
        };
        if let Some(cause) = cause {
            self.authority_event(Event::Withdraw(cause), now_us);
        }
    }

    /// When [`Fencing::shown`](crate::storage::page_coverage::Fencing::shown) reports a newer fence or a regression, `cover_evidence` sends the serving authority a withdrawal event at `now_us`. `cover_evidence` preserves fencing, held entries, and flights.
    pub fn cover_evidence(&mut self, reply: &PageReply, now_us: u64) {
        let shown = (self.coverage.as_ref()).and_then(|fencing| fencing.shown(reply));
        if let Some(withdraw) = shown {
            self.withdrawal_event(withdraw, now_us);
        }
    }

    /// Advances the applied coverage position, as [`Storage::advance_coverage`](crate::storage::Storage::advance_coverage), whose promise the caller makes for every event at or below `position`.
    ///
    /// # Errors
    ///
    /// As for [`Storage::advance_coverage`](crate::storage::Storage::advance_coverage).
    pub fn advance_coverage(&mut self, position: u64) -> Result<Advance, CoverageError> {
        self.volume.storage().advance_coverage(position)
    }

    pub fn readiness(&self) -> crate::storage::Readiness {
        self.volume.readiness()
    }

    pub(crate) fn awaits_publish(&self) -> bool {
        self.volume.awaits_publish()
    }

    pub(crate) fn holds_every_fill(&self) -> bool {
        self.volume.holds_every_fill()
    }

    pub(crate) fn holds_fills(&self) -> bool {
        self.volume.holds_fills()
    }

    pub fn fills_held(&self) -> Option<crate::storage::FillHold> {
        self.volume.fills_held()
    }

    pub fn fills_waiting(&self) -> Option<(u32, u64)> {
        self.put.room_waiting()
    }

    pub(crate) fn note_store_calls(
        &mut self,
        silent: u64,
        calls: Option<crate::storage::store::CallTimes>,
    ) {
        self.store_calls = Some((silent, calls));
    }

    pub fn store_calls(&self) -> Option<(u64, Option<crate::storage::store::CallTimes>)> {
        self.store_calls
    }

    pub(crate) fn note_standby_word(&mut self, word: StandbyWord) {
        self.standby_word = Some(word);
    }

    pub(crate) fn take_standby_word(&mut self) -> Option<StandbyWord> {
        self.standby_word.take()
    }

    pub(crate) fn replacing(&self) -> bool {
        self.volume.replacing()
    }

    /// The capture duty found `named` current on the turn at `now_us`: it deferred a start there, or the capture
    /// policy's triggers alone made a start due and it reached no decision, because its last view did not read
    /// the tenure's record or a planned exit held every elective start. Where the last accepted shard read names
    /// that checkpoint, the checkpoint age of [`Self::report_entry`] counts from `now_us`. So the age of a tenure
    /// with nothing to publish stays below one deferral's distance, through a store outage or a requested exit it
    /// restarts about once a view period, and the age of a tenure whose pass waits keeps counting. The age of an
    /// unchanged tenure keeps counting where the duty makes this call on no turn: between two time ceilings of
    /// its capture policy, with no capture policy, while the tenure's open has not reached `Opened`, while the
    /// duty holds no read of the record or a settling write waits, while the tenure owes a publication, while a
    /// roll is due at the tenure's bound and the log stands within the exit reach of the cut, and once the tenure
    /// refuses every later start.
    pub(crate) fn checkpoint_current(
        &mut self,
        named: crate::failover::records::NamedCheckpoint,
        now_us: u64,
    ) {
        self.ownership_view.current(named, now_us);
    }

    pub(crate) fn replaced(&mut self) {
        self.volume.replaced();
    }

    #[cfg(test)]
    pub(crate) fn lay_left(&mut self, count: u32, piece: usize) {
        self.volume.lay_left(count, piece);
    }

    #[cfg(test)]
    pub(crate) fn certified_to(&self) -> u64 {
        self.volume.certified_to()
    }

    pub(crate) fn certify_to(&mut self, end: u64) {
        self.volume.certify_to(end);
    }

    /// The packets whose bodies the checks hold.
    #[cfg(test)]
    pub(super) fn held_by_checks(&self) -> Vec<&NicHold<'a>> {
        self.checks.held().collect()
    }

    pub(crate) fn lend_ahead(&mut self, ahead: bool) {
        self.volume.lend_ahead(ahead);
    }

    #[cfg(test)]
    pub(crate) fn lends_ahead(&self) -> bool {
        self.volume.lends_ahead()
    }

    #[cfg(test)]
    pub(crate) fn lend_fill(
        &mut self,
        fill: &mut WritableFill<'s, 'a, P>,
        piece: crate::storage::NicHold<'a>,
        checksum: u32,
        budget: &mut WorkBudget,
    ) -> Result<(), (crate::storage::NicHold<'a>, ReceiveError)> {
        fill.lend(&mut self.volume, piece, checksum, budget)
    }

    /// Begins replay once readiness reads `Loaded`, under a subscription to `feed` resuming after position `from`,
    /// as [`Volume::begin_replay`](crate::storage::Volume::begin_replay) does.
    ///
    /// # Errors
    ///
    /// As for [`Volume::begin_replay`](crate::storage::Volume::begin_replay).
    pub(crate) fn begin_replay(
        &mut self,
        feed: crate::storage::FeedContract,
        from: u64,
    ) -> Result<crate::storage::Readiness, crate::storage::ReadinessError> {
        let moved = self.volume.begin_replay(feed, from);
        self.end_rest_at_live(moved);
        moved
    }

    pub(crate) fn begin_replay_under(
        &mut self,
        read: &crate::storage::store::Read<crate::failover::records::ShardRecord>,
        feed: crate::storage::FeedContract,
        from: u64,
    ) -> Result<crate::storage::Readiness, crate::storage::ReadinessError> {
        let moved = self.volume.begin_replay_under(read, feed, from);
        self.end_rest_at_live(moved);
        moved
    }

    /// Reports that replay reached the feed's tip once readiness reads `Replaying`, as
    /// [`Volume::complete_replay`](crate::storage::Volume::complete_replay) does.
    ///
    /// # Errors
    ///
    /// As for [`Volume::complete_replay`](crate::storage::Volume::complete_replay).
    pub fn complete_replay(
        &mut self,
    ) -> Result<crate::storage::Readiness, crate::storage::ReadinessError> {
        let moved = self.volume.complete_replay();
        self.end_rest_at_live(moved);
        moved
    }

    fn end_rest_at_live(
        &mut self,
        moved: Result<crate::storage::Readiness, crate::storage::ReadinessError>,
    ) {
        if moved == Ok(crate::storage::Readiness::Live) {
            self.call_for_maintenance();
        }
    }

    /// Formats the owner's volume through [`Volume::format`](crate::storage::Volume::format): the request is
    /// accepted only while the bootstrap reads `Unformatted`, both root slots read and decoded invalid, and `Ok(())`
    /// reports the accepted request; the RESET writes follow in later polls.
    ///
    /// # Errors
    ///
    /// As for [`Volume::format`](crate::storage::Volume::format).
    pub(crate) fn format(&mut self) -> Result<(), crate::storage::MetadataOutcome> {
        self.volume.format()
    }

    #[cfg(test)]
    pub(crate) fn format_from(
        &mut self,
        fill: impl FnOnce(&mut [u8; 16]) -> Result<(), crate::entropy::EntropyError>,
    ) -> Result<(), crate::storage::MetadataOutcome> {
        self.volume.format_from(fill)
    }

    pub(crate) fn format_under(
        &mut self,
        read: &crate::storage::store::Read<crate::failover::records::ShardRecord>,
    ) -> Result<(), crate::storage::MetadataOutcome> {
        self.volume.format_under(read)
    }

    pub(crate) fn format_undrawn(&mut self) -> crate::storage::MetadataOutcome {
        self.volume.format_undrawn()
    }

    pub(crate) fn volume_format_id(&self) -> Option<crate::storage::FormatId> {
        self.volume.format_id()
    }

    /// The driver under the owner's volume, for a caller that tells its holder of the volume's roots.
    #[cfg(any(test, feature = "measure"))]
    pub(crate) fn volume_disk(&self) -> Option<&D> {
        self.volume.disk_reached()
    }

    pub(crate) fn volume_label(&self) -> crate::storage::Labeled {
        self.volume.label()
    }

    pub(crate) fn volume_guard_first_format(&mut self) {
        self.volume.guard_first_format();
    }

    pub(crate) fn volume_first_format_held(&mut self) -> Option<crate::storage::HeldBack> {
        self.volume.first_format_held()
    }

    pub(crate) fn volume_first_format_check(&self) -> Option<crate::storage::HeldBack> {
        self.volume.first_format_check()
    }

    pub(crate) fn volume_zeroed(&self) -> bool {
        self.volume.zeroed()
    }

    /// Replaces every peer's key with `entries` at key epoch `epoch` in place while no request is live, retiring every session and drawing a fresh boot nonce; the bundle, its attachment and every charge stay, so resident objects serve again once peers bootstrap under the new keys.
    ///
    /// # Errors
    ///
    /// `Poisoned` after a turn unwound, `Rekey(Busy)` with the census while any request is active or draining, `Rekey(Keys)` for a refused key set, or `Entropy`; each changes nothing.
    pub fn rekey(
        &mut self,
        entries: &[KeyEntry<'_>],
        epoch: u32,
        now_us: u64,
    ) -> Result<(), OwnerRekeyError> {
        self.rekey_with_nonce(entries, epoch, now_us, os_entropy)
    }

    /// [`rekey`](Self::rekey) with the fresh boot nonce filled by `nonce`
    /// where `rekey` reads the operating system's entropy: after the
    /// `Poisoned` and `Busy` checks and before the key set is loaded.
    ///
    /// # Errors
    ///
    /// As [`rekey`](Self::rekey).
    pub(super) fn rekey_with_nonce(
        &mut self,
        entries: &[KeyEntry<'_>],
        epoch: u32,
        now_us: u64,
        nonce: impl FnOnce(&mut [u8; 16]) -> Result<(), EntropyError>,
    ) -> Result<(), OwnerRekeyError> {
        self.observe_unwind();
        if self.poisoned {
            return Err(OwnerRekeyError::Poisoned);
        }
        let census = self.requests.census();
        if census.live() > 0 {
            return Err(OwnerRekeyError::Rekey(RekeyError::Busy { census }));
        }
        let nonce = nonce_from(nonce).map_err(OwnerRekeyError::Entropy)?;
        if self.put.keyed_by(&nonce) {
            return Err(OwnerRekeyError::Entropy(EntropyError::Repeated));
        }
        self.sessions
            .rekey(&mut self.ring, entries, epoch, nonce, census)
            .map_err(OwnerRekeyError::Rekey)?;
        self.checks.rekey(&self.ring);
        for peer in 0..self.peers {
            self.retire_peer(PeerId(peer), now_us, None);
        }
        Ok(())
    }

    pub fn body_check_threads(&self) -> usize {
        self.checks.threads()
    }

    pub fn hits_checked_apart(&self) -> bool {
        self.hits_apart
    }

    /// `hits_hashed` returns the keyed data hash and CRC32C byte counts, in that order. Each count is a saturating sum across the owner's thread and the checking threads.
    pub fn hits_hashed(&self) -> (u64, u64) {
        let told = self.hits_told.iter().map(|told| told.read());
        told.fold(self.walks.hashed(), |(tag, crc), (more_tag, more_crc)| {
            (tag.saturating_add(more_tag), crc.saturating_add(more_crc))
        })
    }

    #[cfg(test)]
    pub(super) fn withhold_hits(&mut self, threads: usize) -> Vec<crate::storage::HitTaker> {
        let mut budget = EngineBudget::new(1 << 24);
        let takers = self.volume.check_hits_apart(threads, &mut budget);
        takers.expect("the volume gives its takers once")
    }

    #[cfg(test)]
    pub(super) fn uploads_and_hits_owed(&self) -> [Vec<u64>; 2] {
        let hits = self.volume.hit_bytes_owed();
        [self.checks.owes().collect(), hits.collect()]
    }

    #[cfg(test)]
    pub(super) fn hits_hashed_by_thread(&self) -> Vec<u64> {
        self.hits_told.iter().map(|told| told.read().1).collect()
    }

    #[cfg(test)]
    pub(super) fn body_verdicts(&self) -> u32 {
        self.checks.taken()
    }

    #[cfg(test)]
    pub(super) fn checks_answered(&self) -> bool {
        self.checks.answered()
    }

    /// The verdicts that the owner's turns took back from the checks of fills and of hits.
    #[cfg(any(test, feature = "measure"))]
    pub(crate) fn verdicts_taken(&self) -> u64 {
        u64::from(self.checks.taken()) + self.volume.hit_verdicts()
    }

    /// The maintenance calls that the storage ran or refused.
    #[cfg(any(test, feature = "measure"))]
    pub(crate) fn maintenance_calls(&self) -> u64 {
        self.report.maintained + self.report.maintenance_refused
    }

    pub fn check_bodies_on(
        &mut self,
        cpus: &[usize],
        budget: &mut EngineBudget,
    ) -> std::io::Result<()> {
        if self.checks.out() != 0 {
            return Err(std::io::Error::from(std::io::ErrorKind::ResourceBusy));
        }
        let capacity = checks_capacity(&self.config.put);
        let a_checker = Checker::<NicHold<'a>, Place>::charge(capacity, self.ownership.len());
        let beyond = a_checker.and_then(|bytes| bytes.checked_mul(cpus.len().saturating_sub(1)));
        let more = beyond.map_or(usize::MAX, |bytes| bytes.saturating_sub(self.checks_beyond));
        if let Err(refused) = budget.charge(more) {
            let refused = format!(
                "the queues of {} checking threads beyond the first: {refused:?}",
                cpus.len().saturating_sub(1)
            );
            return Err(std::io::Error::other(refused));
        }
        self.checks_beyond = self.checks_beyond.saturating_add(more);
        let hits = match cpus {
            [] => None,
            _ => {
                // The volume gives its takers once, so the row's charge stands ahead of them.
                if self.hit_queues == 0 {
                    self.hold_results(budget)?;
                    self.hit_queues = Walks::behind_charge();
                }
                match self.volume.check_hits_apart(cpus.len(), budget) {
                    Ok(takers) => {
                        let rings = self.volume.read_shape().hit_checks(cpus.len());
                        self.hit_queues += rings.unwrap_or(0);
                        Some(takers.into_iter().map(|taker| Hits::new(taker, self.crc)))
                    }
                    Err(ChecksApartRefusal::Given) => None,
                    Err(refusal) => {
                        let refused = format!("a hit's checks on the checking thread: {refusal:?}");
                        return Err(std::io::Error::other(refused));
                    }
                }
            }
        };
        self.hits_apart = hits.is_some();
        let started = match hits {
            Some(hits) => {
                let hits: Vec<Hits> = hits.collect();
                self.hits_told.extend(hits.iter().map(Hits::hashed));
                BodyCheckers::start_with(capacity, cpus, &self.ring, hits)?
            }
            None => BodyCheckers::start(capacity, cpus, &self.ring)?,
        };
        drop(std::mem::replace(&mut self.checks, started).end());
        Ok(())
    }

    pub(super) fn hold_results(&mut self, budget: &mut EngineBudget) -> std::io::Result<()> {
        self.walks.hold_behind(budget).map_err(|refusal| {
            let refused = format!("a hit's later results on the owner's thread: {refusal:?}");
            std::io::Error::other(refused)
        })
    }

    /// This owner's boot nonce, which every session it activates carries.
    pub fn boot_nonce(&self) -> [u8; 16] {
        self.sessions.nonce()
    }

    /// When maintenance rests until, or `None` while it has more work.
    #[cfg(test)]
    pub(crate) fn maintain_rest_until_us(&self) -> Option<u64> {
        self.maintain_rest_until_us
            .filter(|until| *until != u64::MAX)
    }

    #[cfg(test)]
    pub(super) fn maintain_passed(&self) -> u32 {
        self.maintain_passed
    }

    /// Whether the turns ask for the write commands of a longer body.
    #[cfg(test)]
    pub(super) fn follows_body(&self) -> bool {
        self.put.follows_body()
    }

    /// The key epoch of this owner's ring, which every frame it seals names.
    #[cfg(test)]
    pub(super) fn key_epoch(&self) -> u32 {
        self.ring.epoch()
    }

    /// The receive windows prepared so far and the GETs they held.
    #[cfg(test)]
    pub(super) fn windows(&self) -> Windows {
        self.windows
    }

    /// The bytes start charged for the receive window's keys and the
    /// lookahead.
    #[cfg(test)]
    pub(super) fn window_charge(&self) -> usize {
        self.window_charge
    }

    /// Whether the lookahead holds no entry.
    #[cfg(test)]
    pub(super) fn preparation_is_empty(&self) -> bool {
        self.preparation.is_empty()
    }

    /// Receive slots that still hold a lease.
    #[cfg(test)]
    pub(super) fn held_receive_leases(&self) -> usize {
        self.scratch.iter().filter(|lease| lease.is_some()).count()
    }

    /// Protected intervals the owner's registration has entered: one per
    /// lookup that reached its pin.
    #[cfg(test)]
    pub(super) fn lookups(&self) -> u64 {
        let storage = self.registration.storage();
        storage
            .registration_report(self.registration.index())
            .map_or(0, |report| report.intervals)
    }

    #[cfg(test)]
    pub(super) fn record_session(&self) -> u64 {
        self.volume.session()
    }

    /// What still keeps the owner from shutting down: the owner not yet closed, live requests, or a volume not yet quiesced.
    pub fn blockers(&self) -> Option<Blockers> {
        let blockers = self.blockers_now();
        let held = blockers.open || blockers.census.live() > 0 || !self.quiesced();
        (held || self.volume.hit_jobs_out() > 0).then_some(blockers)
    }

    fn blockers_now(&self) -> Blockers {
        Blockers {
            open: self.admission != Admission::Closed,
            poisoned: self.poisoned(),
            census: self.requests.census(),
            quiesce: self.quiesce,
        }
    }

    /// Releases the owner once it closed, every request was released and the volume quiesced, so every logical outcome was established before the volume's release consumes its undelivered events; returns the facade, the registration, the quiesce proof, the volume's driver, the transport and the owner's counters.
    ///
    /// # Errors
    ///
    /// The owner and its [`blockers`](Self::blockers); nothing is released and every custody stays.
    pub fn shutdown(mut self) -> Result<Shutdown<'s, P, D, T>, Box<(Self, Blockers)>> {
        if let Some(blockers) = self.blockers() {
            return Err(Box::new((self, blockers)));
        }
        let (report, puts) = (self.report(), self.put_report());
        let volume = self.volume_report();
        let idle = BodyCheckers::start(1, &[], &self.ring);
        let idle = idle.expect("the inline checker starts no thread");
        drop(std::mem::replace(&mut self.checks, idle).end());
        match self.volume.release_driver() {
            Ok((proof, disk)) => Ok(Shutdown {
                cache: self.cache,
                registration: self.registration,
                proof,
                disk,
                transport: self.transport,
                report,
                volume,
                puts,
                tail: Tail::Unread,
            }),
            // A quiesced volume reports `Quiesced` again; the owner comes back whole if the device says otherwise.
            Err(refused) => {
                let (volume, progress) = *refused;
                self.volume = volume;
                self.quiesce = Some(progress);
                let blockers = self.blockers_now();
                Err(Box::new((self, blockers)))
            }
        }
    }

    /// Stops admission and sends at `now_us`, ends every request, cancels every running read while the volume still accepts cancellation, then closes the volume and returns its quiesce progress; later polls keep ticking storage and closing the volume until it quiesces, discard its chunks and release requests as their reads drain.
    pub fn close(&mut self, now_us: u64) -> crate::storage::QuiesceProgress {
        self.admission = Admission::Closed;
        self.observe_unwind();
        let deferred = std::mem::take(&mut self.deferred);
        self.scratch[..deferred].fill_with(|| None);
        self.drop_as(DropReason::Declined, deferred as u64);
        self.sessions.end_sessions();
        self.drop_waiting();
        for peer in 0..self.peers {
            self.retire_peer(PeerId(peer), now_us, Some(FillFailure::Closed));
        }
        // Retiring every peer ended every request, so this cancels every running read.
        self.cancel_ended();
        let progress = self.volume.close_for_terminals();
        self.quiesce = Some(progress);
        progress
    }

    /// Moves admission to `stage` when `stage` lies past the current one. Leaving `Admission::Open`, for either stage,
    /// ends every upload that has not published with `Status::OwnerUnavailable`; an upload that published keeps its
    /// queued PUT RESULT. Entering `DrainStage::Mutations` drops the held INVALIDATEs unacknowledged and ends the
    /// in-flight coverage write with nothing acknowledged, as a `false` [`Owner::cover_open`] does: its reply, should
    /// one reach [`Owner::cover_end`], acknowledges nothing, and a follow-up request it asks for, the saturated write
    /// after a size rejection included, is dropped. The drain first observes an unwound turn and latches a volume loss
    /// into admission. A request
    /// at or below the current drain stage preserves that stage, and lost and closed admission remain unchanged. A
    /// drain that installs a stage or meets the owner draining records `draining` on the exit that
    /// [`Owner::exit_received`] recorded, so an operation that replaced the tracked one during the drain reads
    /// `draining` after the next request.
    /// An unwind during the drain's volume-loss check poisons the owner.
    pub fn drain(&mut self, stage: DrainStage, now_us: u64) {
        self.observe_unwind();
        if self.volume_lost() {
            self.admission.lose();
        }
        #[cfg(test)]
        let stage = match super::owner_drain_tests::planted(
            super::owner_drain_tests::Plant::MutationsAdmitted,
        ) {
            true => DrainStage::Fills,
            false => stage,
        };
        let open = match self.admission {
            Admission::Open => true,
            Admission::Draining(at) if at < stage => false,
            Admission::Draining(_) => {
                if let Some(exit) = self.exit.as_mut() {
                    exit.draining();
                }
                return;
            }
            Admission::Lost | Admission::Closed => return,
        };
        self.admission = Admission::Draining(stage);
        self.volume.page_waits(false);
        if open {
            #[cfg(test)]
            super::owner_drain_tests::left_open();
            self.put.stop_fills(
                &mut self.requests,
                &mut self.serve,
                Status::OwnerUnavailable,
                now_us,
            );
        }
        if stage == DrainStage::Mutations {
            self.drop_held();
            self.volume.refuse_open_runs();
        }
        if let Some(exit) = self.exit.as_mut() {
            exit.draining();
        }
    }

    /// Drops the held INVALIDATEs unacknowledged and ends every coverage write in flight with nothing acknowledged.
    /// The fencing awaits each such write's reply for its page until a later [`Owner::cover_begin`] issues a request
    /// for that page, which [`Fencing::cover_end`](crate::storage::page_coverage::Fencing::cover_end) then awaits in
    /// its place, so the earlier reply refuses `Withdraw::Unpaired`. A reply that arrives first is applied by the
    /// fencing and acknowledges no entry, since its write is no longer in flight.
    fn drop_held(&mut self) {
        self.drop_waiting();
        self.held.land_all();
    }

    /// Observes an unwound turn and latches a volume loss into admission, then records `reason` on the exit
    /// [`Owner::exit_received`] recorded and reopens admission from a drain stage. Both require an authority that is
    /// neither withdrawn nor closed, a live volume and an unpoisoned owner; otherwise `resume` returns false. Returns
    /// whether admission reopened: an open owner returns false and records `reason` if an exit tracker exists.
    /// Uploads and held INVALIDATEs the drain ended stay ended.
    /// An unwind during the resume's volume-loss check poisons the owner.
    pub fn resume(&mut self, reason: crate::failover::report::Resume) -> bool {
        use crate::failover::serving::State;
        self.observe_unwind();
        if self.volume_lost() {
            self.admission.lose();
        }
        let withdrawn = matches!(
            self.volume.authority_state(),
            State::Withdrawn | State::Closed
        );
        let reopen = match self.admission {
            Admission::Draining(_) => true,
            Admission::Open => false,
            Admission::Lost | Admission::Closed => return false,
        };
        if withdrawn || self.poisoned() {
            return false;
        }
        if reopen {
            self.admission = Admission::Open;
            self.volume.page_waits(true);
            self.call_for_maintenance();
        }
        if let Some(exit) = self.exit.as_mut() {
            exit.resumed(reason);
        }
        reopen
    }

    /// Records the accepted planned request `operation`. A call before the drain lets the report entry read
    /// `draining`. Another operation replaces the tracked one, and a repeat of the tracked operation preserves its
    /// status. The request's deadline stays with the caller, which resumes at it before the withdrawal.
    pub fn exit_received(&mut self, operation: crate::failover::report::ExitOperation) {
        use crate::failover::report::ExitTracker;
        let session = self.volume.tenure();
        let authority = self.volume.authority_report();
        let host = session.target().owner;
        (self.exit)
            .get_or_insert_with(|| ExitTracker::new(session.shard(), host))
            .received(operation, &authority);
    }

    /// Whether a published fill's first PUT RESULT waits in the reply rings: the fill published and its client has
    /// yet to be sent the result. A replay of a retained terminal stays out of the count. Reads one counter.
    pub fn put_results_queued(&self) -> bool {
        self.serve.put_results_queued()
    }

    pub(crate) fn fills_unrecorded(&self) -> bool {
        self.volume.pages_stand()
    }

    pub(crate) fn unrecorded_fills(&self) -> u64 {
        self.volume.unrecorded_fills()
    }

    /// Records the planned transfer to `target` the driver submitted, while [`Owner::close`] has closed admission,
    /// the authority stands withdrawn for `Cause::Planned` with no flip request and no transfer is recorded:
    /// `serve::ended` then keeps the withdrawn tenure polling, with nothing received or sent, until the driver
    /// settles it. Returns whether the owner recorded it; an owner whose admission is open or draining records
    /// nothing, a tenure that serves or withdrew for another cause keeps the exit its state names, and an outstanding
    /// or committed transfer stays as it was.
    pub fn transfer_submitted(&mut self, target: crate::failover::records::Host) -> bool {
        let authority = self.volume.authority_report();
        let planned = self.admission == Admission::Closed
            && authority.state == crate::failover::serving::State::Withdrawn
            && authority.withdrawal == Some(crate::failover::serving::Cause::Planned)
            && authority.flip.is_none()
            && self.handoff.is_none();
        if planned {
            self.handoff = Some(Handoff::Outstanding { target });
        }
        planned
    }

    /// Settles the outstanding transfer with the store's acknowledgment `transferred`, whose committed record names
    /// the outstanding target owner of this shard at this tenure's `E + 1` with no standby: the owner's views observe
    /// that record on `volume`, and `serve::ended` ends the tenure `Stopped`. Returns whether it settled; another
    /// record, or no outstanding transfer, leaves the handoff as it was.
    pub fn transfer_committed(
        &mut self,
        transferred: &crate::storage::store::Transferred,
        volume: crate::failover::records::VolumeId,
        now: u64,
    ) -> bool {
        let Some(Handoff::Outstanding { target }) = self.handoff else {
            return false;
        };
        let own = self.volume.tenure().target();
        let record = transferred.committed().value();
        let named = record.shard == self.volume.tenure().shard()
            && record.generation == own.generation
            && record.owner == target
            && record.standby.is_none()
            && Some(record.attempts) == own.attempts.checked_add(1);
        if named {
            self.handoff = Some(Handoff::Committed);
            self.observe_shard_view(volume, Some(transferred.committed()), None, None, now);
        }
        named
    }

    pub fn transfer_answered(&mut self, refused: bool) {
        if let Some(exit) = self.exit.as_mut() {
            exit.transfer_answered(refused);
        }
    }

    /// Clears the planned transfer once its driver decided the exit or the restart.
    pub fn transfer_settled(&mut self) {
        self.handoff = None;
    }

    /// Where the withdrawn owner's planned transfer stands.
    pub fn transfer(&self) -> Option<Handoff> {
        self.handoff
    }

    /// Records that the exit [`Owner::exit_received`] recorded restarts once for `reason`, while it has not ended.
    pub fn exit_restarting(&mut self, reason: crate::failover::report::Restart) {
        if let Some(exit) = self.exit.as_mut() {
            exit.restarting(reason);
        }
    }

    /// Returns the active drain stage, or `None` for open, lost or closed admission.
    pub fn draining(&self) -> Option<DrainStage> {
        match self.admission {
            Admission::Draining(stage) => Some(stage),
            Admission::Open | Admission::Lost | Admission::Closed => None,
        }
    }

    /// The volume's last quiesce progress, once the owner closed.
    pub fn quiesce(&self) -> Option<crate::storage::QuiesceProgress> {
        self.quiesce
    }

    /// The transport, for a test's view of the device custody its chains carry.
    #[cfg(test)]
    pub(super) fn transport(&self) -> &T {
        &self.transport
    }

    /// The transport, for a test's control of the port behind it.
    #[cfg(test)]
    pub(super) fn transport_mut(&mut self) -> &mut T {
        &mut self.transport
    }

    /// Consumes the owner between turns, returning its open volume, transport and custody as they stand; after a turn unwound, `armed` still set, it returns the owner unchanged.
    #[cfg(test)]
    pub(super) fn extract(self) -> Result<Extracted<'s, 'a, 'm, P, D, T>, Box<Self>> {
        if self.armed {
            return Err(Box::new(self));
        }
        let Self {
            cache,
            registration,
            volume,
            requests,
            put,
            transport,
            ..
        } = self;
        Ok(Extracted {
            custody: Custody {
                requests,
                _put: put,
            },
            bundle: Bundle {
                cache,
                registration,
                volume,
            },
            transport,
        })
    }
}

/// What a consuming extraction returns: the bundle with its volume open, the transport, and the custody the owner held, its request records and upload lanes, which keep every chunk, fill and source they hold until the caller drops them.
#[cfg(test)]
pub(super) struct Extracted<'s, 'a, 'm, P: Platform, D: Disk, T> {
    pub(super) custody: Custody<'s, 'a, 'm, P>,
    pub(super) bundle: Bundle<'s, 'a, P, D>,
    pub(super) transport: T,
}

/// The request records and upload lanes an extracted owner held.
#[cfg(test)]
pub(super) struct Custody<'s, 'a, 'm, P: Platform> {
    pub(super) requests: Requests<ValidatedChunk<'a>, Put<'s, 'a, P>>,
    /// Held for the receive leases its lanes hold, which return when it drops.
    _put: PutCore<'m>,
}

/// What a shut-down owner returns: the facade and registration, the volume's quiesce proof and its driver, the transport, and the owner's counters with its PUTs'.
pub struct Shutdown<'s, P: Platform, D, T> {
    pub cache: Cache<'s, P>,
    pub registration: Registration<'s, P>,
    pub proof: Quiesced,
    /// `Volume::release_driver` returns this driver.
    /// `Quiesced::AllReturned` proves that every command in the table has returned.
    /// The driver may still run after `Quiesced::AllReturned`. Before detaching the driver, the caller must prove the driver has stopped and undo the native [`ArenaRegistration`](crate::native::ArenaRegistration) through which the driver reached the arena.
    pub disk: D,
    /// The caller must stop the transport's device before undoing the native [`ArenaRegistration`](crate::native::ArenaRegistration).
    pub transport: T,
    pub report: OwnerReport,
    /// The volume's counters behind every poll of the drain.
    pub volume: crate::storage::VolumeReport,
    /// The PUTs' counters as the owner's last poll left them, behind every terminal its stop took.
    pub puts: super::put::PutReport,
    /// [`Owner::shutdown`] sets `tail` to [`Tail::Unread`].
    pub tail: Tail,
}

/// One reading, at an owner's shutdown, of the journal's pending records and of the answered fills that no
/// record names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tail {
    Records(u64),
    Unread,
}

/// What keeps an owner from shutting down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Blockers {
    /// The owner has not closed.
    pub open: bool,
    /// A turn unwound, so admission ended while every read kept its custody.
    pub poisoned: bool,
    /// Requests still active or draining, each holding its read's custody.
    pub census: super::requests::RequestCensus,
    /// The volume's last quiesce progress.
    pub quiesce: Option<crate::storage::QuiesceProgress>,
}

/// Why a re-key did not run; nothing changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnerRekeyError {
    Rekey(RekeyError),
    Entropy(EntropyError),
    /// A turn unwound, so the state a re-key would keep may be half applied.
    Poisoned,
}

/// A refused start: why, and the bundle and transport it returns.
pub struct Refused<'s, 'a, P: Platform, D: Disk, T> {
    pub error: OwnerError,
    pub bundle: Bundle<'s, 'a, P, D>,
    pub transport: T,
}

/// The peers an owner serves: one principal per peer, in [`PeerId`] order, their keys at key epoch `epoch`, and the principals granted PUT.
#[derive(Debug, Clone, Copy)]
pub struct Keys<'k> {
    pub principals: &'k [u32],
    pub entries: &'k [KeyEntry<'k>],
    pub epoch: u32,
    /// The principals that may PUT, each one of `principals`; every other peer is refused PUT. A re-key keeps the grant.
    pub put: &'k [u32],
}

impl<P: Platform, D: Disk, T> std::fmt::Debug for Refused<'_, '_, P, D, T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Refused")
            .field("error", &self.error)
            .finish_non_exhaustive()
    }
}

/// PUT DATA datagrams authenticated in one pass, the width of the SHA-256 kernel's chain group.
const DATA_GROUP: usize = 4;

/// Clearing a peer's pending answer for a frame from another wire version starts the cooldown in microseconds, even if the owner discards the answer.
const FOREIGN_ANSWER_US: u64 = 100_000;

const LOOKS: u32 = 3;

const HAND_OVER: usize = 32;

fn checks_capacity(put: &PutConfig) -> u32 {
    put.puts.saturating_mul(put.window).max(1)
}

trait DataPass<'f, 'b: 'f> {
    type Verified;

    /// Whether a call of three frames counts in [`TRIPLED_DATA`].
    #[cfg(test)]
    const TALLIES: bool;

    fn verify<const N: usize>(
        &self,
        frames: [(&'f Frame<'b>, PeerId); N],
    ) -> [Result<Self::Verified, AuthError>; N];
}

struct HeaderPass<'r>(&'r KeyRing, u32);

struct BodyPass<'r>(&'r KeyRing, u32);

impl<'f, 'b: 'f> DataPass<'f, 'b> for HeaderPass<'_> {
    type Verified = HeaderAuthenticated<'f, 'b>;

    #[cfg(test)]
    const TALLIES: bool = true;

    fn verify<const N: usize>(
        &self,
        frames: [(&'f Frame<'b>, PeerId); N],
    ) -> [Result<Self::Verified, AuthError>; N] {
        self.0
            .authenticate_headers(frames, self.1, Direction::ClientToOwner)
    }
}

impl<'f, 'b: 'f> DataPass<'f, 'b> for BodyPass<'_> {
    type Verified = Authenticated<'f, 'b>;

    #[cfg(test)]
    const TALLIES: bool = false;

    fn verify<const N: usize>(
        &self,
        frames: [(&'f Frame<'b>, PeerId); N],
    ) -> [Result<Self::Verified, AuthError>; N] {
        self.0
            .authenticate_claimed(frames, self.1, Direction::ClientToOwner)
    }
}

fn in_groups<'f, 'b: 'f, V: DataPass<'f, 'b>, const N: usize>(
    pass: &V,
    parsed: &'f [Option<(Frame<'b>, PeerId)>; N],
) -> [Option<Result<V::Verified, AuthError>>; N] {
    let mut verdicts: [Option<Result<V::Verified, AuthError>>; N] = std::array::from_fn(|_| None);
    let mut pending = [0usize; N];
    let mut count = 0;
    for (at, frame) in parsed.iter().enumerate() {
        if frame.is_some() {
            pending[count] = at;
            count += 1;
        }
    }
    let frame = |at: usize| {
        let (frame, peer) = parsed[pending[at]].as_ref().expect("present");
        (frame, *peer)
    };
    let mut next = 0;
    if count == N {
        let verified = pass.verify::<N>(std::array::from_fn(frame));
        for (at, verdict) in pending.into_iter().zip(verified) {
            verdicts[at] = Some(verdict);
        }
        next = count;
    } else if count == 3 {
        let verified = pass.verify::<3>(std::array::from_fn(frame));
        for (at, verdict) in pending.into_iter().zip(verified) {
            verdicts[at] = Some(verdict);
        }
        #[cfg(test)]
        if V::TALLIES {
            TRIPLED_DATA.with(|count| count.set(count.get() + 3));
        }
        next = count;
    }
    while count - next >= 2 {
        let [first, second] = pass.verify([frame(next), frame(next + 1)]);
        verdicts[pending[next]] = Some(first);
        verdicts[pending[next + 1]] = Some(second);
        next += 2;
    }
    if next < count {
        let [verdict] = pass.verify([frame(next)]);
        verdicts[pending[next]] = Some(verdict);
    }
    verdicts
}

#[derive(Clone, Copy)]
struct Opening {
    opened: Opened,
    table: RequestId,
    count: u32,
}

struct Run {
    opening: Opening,
    header: [u8; HEADER_LEN],
}

/// A turn hands over a queued fragment at once when the upload copies it or has at most [`SHORT_FRAGMENTS`] fragments.
#[inline(always)]
fn goes_at_once(place: Place, count: u32) -> bool {
    place.copied() || count <= SHORT_FRAGMENTS
}

#[inline(always)]
fn hand_over_at() -> usize {
    #[cfg(not(test))]
    let full = HAND_OVER;
    #[cfg(test)]
    let full = HAND_OVER_AT.get().min(HAND_OVER);
    full
}

#[inline]
fn is_put_data(bytes: &[u8]) -> bool {
    bytes.get(KIND_AT) == Some(&(Kind::PutData as u8))
}

/// `granted_count` returns the fragment count of PUT DATA whose [`PUT_AHEAD`] flag is clear. A PUT DATA frame with the flag set retains its order relative to the PUT BEGIN and PUT PREPARE frames its claim requires when they share a batch.
#[inline]
fn granted_count(bytes: &[u8]) -> Option<u32> {
    let (count, flags) = raw_count_and_flags(bytes).filter(|_| is_put_data(bytes))?;
    (flags & PUT_AHEAD == 0).then_some(count)
}

#[inline]
fn is_long(bytes: &[u8]) -> bool {
    is_put_data(bytes) && raw_count_and_flags(bytes).is_some_and(|(count, _)| count > SHORT_BODY)
}

#[inline]
fn is_offered_data(bytes: &[u8]) -> bool {
    is_put_data(bytes)
        && bytes
            .get(FLAGS_AT)
            .is_some_and(|flags| flags & PUT_AHEAD == 0)
}

#[inline]
fn is_put_begin(bytes: &[u8]) -> bool {
    bytes.get(KIND_AT) == Some(&(Kind::PutBegin as u8))
}

#[inline]
fn is_put_prepare(bytes: &[u8]) -> bool {
    bytes.get(KIND_AT) == Some(&(Kind::PutPrepare as u8))
}

#[inline]
fn raw_request(bytes: &[u8]) -> Option<u64> {
    let field = bytes.get(REQUEST_AT..)?.first_chunk()?;
    Some(u64::from_be_bytes(*field))
}

/// Whether the kind byte of `bytes` says GET; false for bytes that end before it.
#[inline]
fn is_get(bytes: &[u8]) -> bool {
    bytes.get(KIND_AT) == Some(&(Kind::Get as u8))
}
type OwnershipReply = (Header, Option<super::ownership::Tenure>);

/// What a turn's ownership reply did with the turn's sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OwnershipSend {
    /// The sends the reply spent, 0 or 1. A send of which the transport takes no frame and reports no error spends 1, and its reply returns to the queue.
    Spent(usize),
    /// The serving authority denied a reply bound to the tenure its own admission, which ends the batch as a bootstrap reply's denial does. A reply bound to no tenure takes no such admission.
    Denied,
    /// The transport refused the reply as recovery due, which ends the batch, since nothing leaves ahead of the recovery: the reply returns to the queue, and a send sequence it took goes back to its session.
    Due,
}

/// What a turn's bootstrap round left the batch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReplyRound {
    /// The sends and the control credits the round left, in that order.
    Left(usize, usize),
    /// The serving authority refused the round at the latest deadline sample, ahead of any visit: the turn sends no bootstrap reply and no data, and its ownership reply is still visited where the owner does not serve.
    Refused,
    /// The serving authority denied a visited reply its own admission, which ends the batch with no further visit.
    Denied,
    /// The transport refused a visited reply as recovery due, which ends the batch with no further visit, since nothing leaves ahead of the recovery: the reply stays in its slot with the waiting count.
    Due,
}

/// The receive window's capacity `C = min(batch, BatchMax)`, `BatchMax` zero without an index, when `C >= 2` and `lookup_work >= AHEAD`; otherwise zero.
fn window_width<P: Platform>(config: &OwnerConfig, storage: &crate::storage::Storage<P>) -> usize {
    let max = storage
        .index_geometry()
        .map_or(0, crate::index::ValidatedIndex::batch_max);
    let width = (config.batch as usize).min(max);
    if width >= 2 && config.lookup_work >= AHEAD {
        width
    } else {
        0
    }
}

/// The lease of a received datagram that may start or extend a receive window: a leased datagram from a configured peer whose kind byte says GET, the only kind that can parse as a GET.
#[inline]
fn get_candidate<'l, 'm>(
    lease: &'l Option<PacketLease<'m>>,
    meta: Received,
) -> Option<&'l PacketLease<'m>> {
    let lease = lease.as_ref()?;
    meta.peer?;
    is_get(lease.bytes()).then_some(lease)
}

/// The number of 192-byte chunks of a datagram that has the packed shape and that datagram's peer, `None` for every
/// other datagram. The shape
/// is a leased datagram from a configured peer with a clear truncation flag, whose length is exactly `k` whole 192-byte frames for `k` from 2 to [`MAX_PACKED_GETS`], and whose every frame's kind
/// byte says GET. The test reads the metadata, the length and the kind bytes alone, before any parse. `parse` refuses
/// every datagram of that shape, because a GET frame declares an empty body, so the shape gives no datagram `parse`
/// accepts a second meaning.
#[inline]
fn packed_gets(lease: Option<&PacketLease<'_>>, meta: Received) -> Option<(usize, PeerId)> {
    let lease = lease?;
    // One frame's length is below the shape's two frames.
    if lease.len() == HEADER_LEN {
        return None;
    }
    let (frames, rest) = lease.bytes().as_chunks::<HEADER_LEN>();
    let peer = meta.peer?;
    (!meta.truncated
        && rest.is_empty()
        && (2..=MAX_PACKED_GETS).contains(&frames.len())
        && frames.iter().all(|frame| is_get(frame)))
    .then_some((frames.len(), peer))
}

/// The tag input of the frame from `peer` whose authenticated bytes are `header`, a frame whose tag covers the header
/// and an empty body, when the ring admits its principal and key epoch for that peer. It inlines into the window's
/// tag pass, where a group's chains start once its frames' inputs are built.
#[inline]
fn tag_input<'b>(
    ring: &KeyRing,
    endpoint: u32,
    header: &'b [u8; AUTHENTICATED_LEN],
    peer: PeerId,
) -> Option<(MacInput<'b>, PeerId)> {
    let (principal, key_epoch) = principal_and_key_epoch(header);
    if !ring.admits(peer, principal, key_epoch) {
        return None;
    }
    let input = MacInput {
        endpoint,
        direction: Direction::ClientToOwner,
        header,
        body: [&[], &[]],
    };
    Some((input, peer))
}

/// The unhandled frames of the packed datagram being handled, for the window scan that starts at the first of them.
struct Own<'s, 'l> {
    /// The frames from the one the scan starts at to the datagram's end.
    frames: &'l [[u8; HEADER_LEN]],
    /// The datagram's metadata.
    received: Received,
    /// Where the scan leaves what each of `frames` parsed to, position by position, for that frame's handling.
    scanned: &'s mut [Option<Frame<'l>>],
}

/// The frames of the datagrams in receive slots `next..end`, while each datagram may start or extend a receive
/// window: every frame of a packed datagram, and a lone datagram [`get_candidate`] admits. Each comes with its bytes
/// and its datagram's metadata, and the first other datagram ends the walk, so its frames are a contiguous run across
/// datagram boundaries.
fn window_frames<'l>(
    scratch: &'l [Option<PacketLease<'_>>],
    meta: &'l [Received],
    next: usize,
    end: usize,
) -> impl Iterator<Item = (&'l [u8], Received)> {
    let (mut slot, mut frame) = (next, 0);
    // The frame count of the packed datagram at `slot` once read, zero for a lone datagram.
    let mut frames = None;
    std::iter::from_fn(move || {
        let lease = scratch[..end].get(slot)?;
        let received = meta[slot];
        let packed = *frames.get_or_insert_with(|| {
            packed_gets(lease.as_ref(), received).map_or(0, |(frames, _)| frames)
        });
        let bytes = if packed > 0 {
            let bytes = lease
                .as_ref()?
                .bytes()
                .get(frame * HEADER_LEN..(frame + 1) * HEADER_LEN)?;
            frame += 1;
            bytes
        } else {
            let lease = get_candidate(lease, received)?;
            frame = 1;
            lease.bytes()
        };
        if frame >= packed.max(1) {
            (slot, frame, frames) = (slot + 1, 0, None);
        }
        Some((bytes, received))
    })
}

/// A datagram whose tag can be computed before it parses: an untruncated ACK, PUT BEGIN, PUT PREPARE or PUT CANCEL from a known peer. The canonical frame of each of these kinds has an empty body, so the tag covers the header alone, and a frame of one of them that names a body fails to parse, whatever its tag.
#[inline]
fn bare_candidate<'l, 'm>(
    lease: &'l Option<PacketLease<'m>>,
    meta: Received,
) -> Option<&'l PacketLease<'m>> {
    const BARE: [u8; 4] = [
        Kind::Ack as u8,
        Kind::PutBegin as u8,
        Kind::PutPrepare as u8,
        Kind::PutCancel as u8,
    ];
    let lease = lease.as_ref()?;
    meta.peer?;
    (!meta.truncated
        && lease
            .bytes()
            .get(KIND_AT)
            .is_some_and(|kind| BARE.contains(kind)))
    .then_some(lease)
}

/// The frame `bytes` holds, parsed with the truncation flag of the datagram `meta` describes, and that datagram's peer; or the reason of the first check it failed. `bytes` is a lone datagram's bytes or one frame of a packed datagram. The peer check runs first, so a datagram from no configured peer returns [`DropReason::NoPeer`] ahead of the parse.
#[inline]
fn parse_received<'l>(
    crc: crate::storage::Crc32c,
    bytes: &'l [u8],
    meta: Received,
) -> Result<(Frame<'l>, PeerId), DropReason> {
    let peer = meta.peer.ok_or(DropReason::NoPeer)?;
    let frame = parse(crc, bytes, meta.truncated).map_err(parse_reason)?;
    Ok((frame, peer))
}

#[cold]
#[inline(never)]
fn parsed_put_data<'l>(
    crc: crate::storage::Crc32c,
    lease: &'l PacketLease<'_>,
    meta: Received,
) -> Result<(Frame<'l>, PeerId), DropReason> {
    let (frame, peer) = parse_received(crc, lease.bytes(), meta)?;
    (frame.header().kind == Kind::PutData)
        .then_some((frame, peer))
        .ok_or(DropReason::Kind)
}

fn parse_reason(error: super::frame::FrameError) -> DropReason {
    match error {
        super::frame::FrameError::Truncated => DropReason::Truncated,
        super::frame::FrameError::Version { .. } => DropReason::Version,
        _ => DropReason::Malformed,
    }
}

type AdmittedData = (Admitted, Header);

/// When the volume is available, a refusal with `ends == true` ends the upload with `IntegrityError`; a refusal with `ends == false` affects only the frame.
#[derive(Debug, Clone, Copy)]
struct Unsettled {
    reason: DropReason,
    ends: bool,
}

impl Unsettled {
    fn frame(reason: DropReason) -> Self {
        Self {
            reason,
            ends: false,
        }
    }

    fn upload(reason: DropReason) -> Self {
        Self { reason, ends: true }
    }
    fn session(reject: SessionReject) -> Self {
        Self {
            reason: DropReason::Session,
            ends: !matches!(reject, SessionReject::Duplicate | SessionReject::Stale),
        }
    }
}

/// A handler's or the PUT core's acceptance, or [`DropReason::Declined`].
fn declined(accepted: bool) -> Result<(), DropReason> {
    accepted.then_some(()).ok_or(DropReason::Declined)
}

#[inline]
fn set_slot(words: &mut [u64], slot: u16) {
    words[usize::from(slot) / 64] |= 1 << (slot % 64);
}

#[inline]
fn slot_set(words: &[u64], slot: u32) -> bool {
    (words.get(slot as usize / 64)).is_some_and(|word| (word >> (slot % 64)) & 1 == 1)
}

/// The live request bound to read `op`.
fn request_of(by_op: &[Option<u16>], bound: &[Option<Bound>], op: ReadOp) -> Option<RequestId> {
    let slot = (*by_op.get(op.slot as usize)?)?;
    let read = bound[usize::from(slot)]?;
    (read.op == op).then_some(read.request)
}

/// Events one storage tick may push: a chunk and an outcome per read operation, plus the two spare slots a tick needs before it works.
pub(crate) fn events(shape: &ReadShape) -> usize {
    2 * shape.read_ops as usize + 2
}

fn inputs(shape: &ReadShape) -> GeometryInputs {
    GeometryInputs {
        record_chunk_len: shape.chunk_len,
        response_buffer_len: shape.response_buffer_len,
        device_max_transfer: shape.max_transfer,
        header_max: shape.header_max,
    }
}

/// The wire status of a lookup error.
pub(super) fn lookup_status(error: LookupError) -> Status {
    match error {
        LookupError::Missing => Status::Missing,
        LookupError::Expired => Status::Expired,
        LookupError::Contended => Status::Contended,
        LookupError::LeaseLimit => Status::LeasePressure,
        // The object's rights are full.
        LookupError::RetainLimit => Status::ObjectPressure,
        LookupError::ClockUnavailable => Status::ClockUnavailable,
        LookupError::Closed => Status::Closed,
    }
}

/// The wire status of a read refusal, and whether a correct owner never sees it.
pub(super) fn refusal_status(refusal: ReadRefusal) -> (Status, bool) {
    let status = match refusal {
        ReadRefusal::PoolExhausted => Status::RetransmissionPressure,
        ReadRefusal::OpsExhausted => Status::ReadOpsPressure,
        ReadRefusal::Submit(Refusal::TableFull { .. })
        | ReadRefusal::Submit(Refusal::Device(crate::storage::SubmitRefusal {
            reason: crate::storage::RefusalReason::QueueFull,
            ..
        })) => return (Status::OwnerUnavailable, true),
        ReadRefusal::Submit(Refusal::Closed) => Status::OwnerUnavailable,
        ReadRefusal::Submit(_) => Status::DeviceError,
        ReadRefusal::Layout => Status::IntegrityError,
        ReadRefusal::Closed => Status::Closed,
        ReadRefusal::Lost => Status::OwnerUnavailable,
        ReadRefusal::ForeignLease => return (Status::OwnerUnavailable, true),
        ReadRefusal::HolderRights => Status::ObjectPressure,
        ReadRefusal::Declined => Status::RequestPressure,
    };
    (status, false)
}

/// The wire status of a read that ended other than complete, where `verified` says an earlier extent's header verified: a first extent's header naming another key, the lookup's fingerprint false positive or another key's record at that extent or the device answered the read from another extent, answers `Missing`, and a later extent's, reached through the object's block, an integrity failure.
pub(super) fn read_status(status: ReadStatus, verified: bool) -> Status {
    match status {
        ReadStatus::DeviceError => Status::DeviceError,
        ReadStatus::Short => Status::Short,
        ReadStatus::HeaderMismatch(HeaderMismatch::Key) if !verified => Status::Missing,
        ReadStatus::HeaderMismatch(_) | ReadStatus::ChunkMismatch { .. } => Status::IntegrityError,
        ReadStatus::Cancelled => Status::Cancelled,
        ReadStatus::TimedOut => Status::TimedOut,
        ReadStatus::Quiesced => Status::Closed,
        ReadStatus::Lost => Status::OwnerUnavailable,
        // A complete read without its header's information names no manifest.
        ReadStatus::Complete => Status::IntegrityError,
    }
}

/// What one frame's send came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sent {
    Taken,
    /// The transport took no frame of the send and reported no error, as one that would block. The frame waits for the next poll.
    Blocked,
    /// The transport refused the send as recovery due, ahead of any post. The frame stays with the owner for a later poll behind the recovery, as behind [`Blocked`](Self::Blocked), and a send sequence taken for it goes back to its session.
    Due,
    /// The frame failed to encode or tag, or the transport failed it; the report counts it in `failed`, the transfer core treats it as sent and lost, and retries recover it.
    Failed,
}

impl Sent {
    fn record(self, report: &mut OwnerReport) {
        match self {
            Self::Taken => report.sent += 1,
            Self::Blocked | Self::Due => {}
            Self::Failed => report.failed += 1,
        }
    }
}

#[cfg(test)]
impl<'s, 'a, 'm, P: Platform, D: Disk, T: Datagrams<'a>> Owner<'s, 'a, 'm, P, D, T> {
    /// Spends `peer`'s send sequence, so the next frame toward it finds the session exhausted.
    pub(super) fn exhaust_sends(&mut self, peer: PeerId) {
        self.sessions.set_send(peer, u64::MAX);
    }

    /// Whether the next turn runs a grant pass over the bound reads.
    pub(super) fn grant_pending(&self) -> bool {
        self.regrant
    }

    /// The reply round's count of waiting bootstrap replies, which equals the entries of `replies` that hold one.
    pub(super) fn waiting_replies(&self) -> u32 {
        assert_eq!(
            self.waiting as usize,
            self.replies.iter().flatten().count(),
            "the waiting count names the queued replies"
        );
        self.waiting
    }
}

/// The send round checks loss after successful authority admission before staging and again after each successful admission recheck before `transport.send`.
#[inline(always)]
fn lost_at_grant<P: Platform, D: Disk>(volume: &Volume<'_, '_, P, D>) -> bool {
    volume.is_lost()
}

/// A loss detected at grant ends admission for the rest of the attach.
fn grant_lost<P: Platform, D: Disk>(
    volume: &Volume<'_, '_, P, D>,
    admission: &mut Admission,
) -> bool {
    let lost = lost_at_grant(volume);
    if lost {
        admission.lose();
    }
    lost
}

/// The owner's send side for one batch of the transfer core's frames.
struct Sender<'o, 's, 'a, P: Platform, D: Disk, T> {
    volume: &'o Volume<'s, 'a, P, D>,
    token: Option<crate::failover::serving::Token>,
    crc: crate::storage::Crc32c,
    ring: &'o KeyRing,
    sessions: &'o mut Sessions,
    endpoint: u32,
    transport: &'o mut T,
    headers: &'o mut [[u8; HEADER_LEN]],
    exhausted: &'o mut Vec<PeerId>,
    report: &'o mut OwnerReport,
    /// Set by a round the serving window denied: the count of that round's leading frames that end at the last datagram a failed transport call was charged to, none ahead of the round's first call. [`send`](Self::send) credits the transfer core this count in place of the round's pull count, so each frame behind it stays staged for a later poll.
    denied: Option<usize>,
}

impl<'a, P: Platform, D: Disk, T: Datagrams<'a>> Sender<'_, '_, 'a, P, D, T> {
    /// Returns the count of leading frames the transfer core settles as sent.
    #[inline(always)]
    fn send<'c>(&mut self, frames: &mut (impl Frames<'c, 'a> + ?Sized)) -> usize {
        let mut consumed = 0;
        loop {
            // When a positive `size_hint` upper bound fits a smaller round, the round fills fewer array slots and sends the same frames per transport call as a `SEND_ROUND` round.
            let (sent, last) = match frames.size_hint().1 {
                // A zero upper bound ends the batch before a round requests admission.
                Some(0) => return consumed,
                Some(left) if left <= SMALL_ROUND => self.round::<SMALL_ROUND>(frames),
                Some(left) if left <= BATCH_ROUND => self.round::<BATCH_ROUND>(frames),
                _ => self.round::<SEND_ROUND>(frames),
            };
            if let Some(settled) = self.denied.take() {
                return consumed + settled;
            }
            consumed += sent;
            if last {
                return consumed;
            }
        }
    }

    /// Returns the count of frames treated as sent and whether the batch ends. A round the serving window denies, at its grant or ahead of a transport call, returns the count of frames it pulled, ends the batch and sets `denied`.
    #[inline(always)]
    fn round<'c, const N: usize>(
        &mut self,
        frames: &mut (impl Frames<'c, 'a> + ?Sized),
    ) -> (usize, bool) {
        const { assert!(N <= u64::BITS as usize) };
        let Self {
            crc,
            ring,
            sessions,
            endpoint,
            transport,
            headers,
            exhausted,
            report,
            volume,
            token,
            denied,
        } = self;
        let (crc, endpoint) = (*crc, *endpoint);
        let reply = crate::failover::serving::Operation::Reply {
            lineage: token.map_or(0, |t| t.lineage),
        };
        // The initial admission and loss checks govern staging. If admission fails, the round pulls the frames one round holds, settles none and ends the batch before staging.
        let Ok(admitted) = volume.admit_authority_at_sample(reply, *token) else {
            *denied = Some(0);
            return (frames.take(N.min(headers.len())).count(), true);
        };
        let tenure = super::owner_view::tenure_of(admitted);
        let lost = lost_at_grant(volume);
        let room = N.min(headers.len());
        // The round's frames by their place among the frames it pulled. `headers[at]` holds the frame encoded and `outgoing[at]` what the transport reads of it, whose header is set behind its tag.
        let mut outgoing = [EMPTY; N];
        let mut round = Round {
            staged: 0,
            peers: [PeerId(0); N],
            digests: [None; N],
            resends: [0; N],
        };
        let mut marks = Marks { held: 0, spent: 0 };
        let (mut pulled, mut more) = (0, true);
        while pulled < room {
            // The frame is read where `next` returned it. Moving it out of the `Option` would copy the whole frame, its header included, to a second slot with loads wider than the stores that just wrote it.
            let mut next = frames.next();
            let Some(frame) = next.as_mut() else {
                more = false;
                break;
            };
            let at = pulled;
            pulled += 1;
            let withheld = lost & !refusal(frame.header.kind as u8);
            if withheld | (sessions.tenure(frame.peer) != Some(tenure)) {
                continue;
            }
            if under_session(sessions, ring, frame).is_none() {
                continue;
            }
            let header = &frame.header;
            let payload = [frame.payload[0].bytes(), frame.payload[1].bytes()];
            // `under_session` sets `header.sequence` to `u64::MAX` when `Sessions::take_sequence` returns `SessionReject::Exhausted`.
            if header.sequence == u64::MAX {
                let encoded = &mut headers[at];
                encode_unsequenced((crc, frame.body_crc), header, payload, encoded);
                marks.spent |= 1 << at;
                marks.held |= 1 << at;
            } else if encode_with_body_crc(crc, header, payload, frame.body_crc, &mut headers[at])
                .is_err()
            {
                sessions.give_back(frame.peer, header.sequence);
                report.failed += 1;
                continue;
            }
            outgoing[at].peer = frame.peer;
            outgoing[at].payload = frame.payload;
            round.stage(at, frame.peer, frame.digest);
            round.resends[at] = frame.resend;
            if header.kind != Kind::Data || header.count < 2 || header.sequence == u64::MAX {
                continue;
            }
            // The frames behind it in its body's run share its peer, its session and its tenure.
            let Some(cursor) = sessions.send_cursor(frame.peer) else {
                continue;
            };
            let (leaders, behind) = headers.split_at_mut(pulled);
            let leader = Leader::of(&leaders[at]);
            for encoded in &mut behind[..room - pulled] {
                if *cursor == u64::MAX {
                    break;
                }
                let Some(fragment) = frames.follow(&mut outgoing[pulled].payload) else {
                    break;
                };
                let own = InRun {
                    sequence: *cursor,
                    index: fragment.index,
                    offset: fragment.offset,
                    datagram_len: fragment.len,
                    body_crc: fragment.body_crc,
                };
                leader.encode_behind(crc, &own, encoded);
                *cursor += 1;
                outgoing[pulled].peer = frame.peer;
                round.stage(pulled, frame.peer, fragment.digest);
                pulled += 1;
            }
        }
        if pulled == 0 {
            return (0, true);
        }
        // Bit `at` is set while `headers[at]` holds a staged frame without its tag.
        let mut untagged = round.staged;
        let mut left = untagged;
        while left.count_ones() >= 4 {
            let mut group = [0; 4];
            for at in &mut group {
                *at = left.trailing_zeros() as usize;
                left &= left - 1;
            }
            if seal_four(ring, endpoint, (&outgoing, &round.digests), headers, group) {
                for at in group {
                    untagged &= !(1 << at);
                }
            }
        }
        let mut waiting: Option<usize> = None;
        for at in 0..room {
            if untagged >> at & 1 == 0 {
                continue;
            }
            let Some(first) = waiting.take() else {
                waiting = Some(at);
                continue;
            };
            let (front, back) = headers.split_at_mut(at);
            let (a, b) = (&mut front[first], &mut back[0]);
            let (mut da, mut db) = ([0; DATA_DIGEST_LEN], [0; DATA_DIGEST_LEN]);
            let outbound = (endpoint, Direction::OwnerToClient);
            let tags = match (
                mac_input(
                    ring,
                    a,
                    (&outgoing[first], &round.digests[first]),
                    outbound,
                    &mut da,
                ),
                mac_input(
                    ring,
                    b,
                    (&outgoing[at], &round.digests[at]),
                    outbound,
                    &mut db,
                ),
            ) {
                (Some(ia), Some(ib)) => {
                    ring.tag_pair([round.peers[first], round.peers[at]], [&ia, &ib])
                }
                _ => None,
            };
            match tags {
                Some([ta, tb]) => {
                    seal(a, ta);
                    seal(b, tb);
                }
                None => {
                    for (encoded, at) in [(a, first), (b, at)] {
                        if !seal_tag(ring, endpoint, (&outgoing[at], &round.digests[at]), encoded) {
                            hold_untagged(&mut marks, at, report);
                        }
                    }
                }
            }
        }
        if let Some(at) = waiting
            && !seal_tag(
                ring,
                endpoint,
                (&outgoing[at], &round.digests[at]),
                &mut headers[at],
            )
        {
            hold_untagged(&mut marks, at, report);
        }
        let mut restaged = lost;
        let mut accepted = 0;
        loop {
            // Each outgoing frame's place among the frames pulled this round.
            let mut position = [0; N];
            let offers = round.staged & !marks.held;
            let mut sendable = offer(&mut outgoing, &mut position, headers, offers);
            let resent = round.resends[..pulled].iter().any(|resend| *resend != 0);
            // A call fails only when it took nothing; the owner charges the failure to the leading datagram and sends the rest in a further call, and a closed transport fails them all.
            let mut withdrawn = false;
            while accepted < sendable {
                // The serving window can expire during staging, so the round rechecks admission and loss immediately before each `transport.send`. A window that ended settles the frames through the last datagram a failed call was charged to, and none behind it: none ahead of the first call, whose staged sequences go back to their sessions. A frame the round withheld behind that datagram was never offered and stays with its caller; one withheld ahead of it lies inside the prefix and is settled with it, as on a short take. Each frame a call offered keeps its sequence.
                if volume.admit_authority(reply, *token).is_err() {
                    let settled = if accepted == 0 {
                        round.restore(sessions, headers, !marks.spent);
                        0
                    } else {
                        position[accepted - 1] + 1
                    };
                    if marks.spent != 0 {
                        round.settle(sessions, exhausted, marks.spent, settled);
                    }
                    *denied = Some(settled);
                    return (pulled, true);
                }
                if lost_at_grant(volume) {
                    if accepted == 0 && !restaged {
                        withdrawn = true;
                        break;
                    }
                    sendable = keep_refusals(&mut outgoing, &mut position, (accepted, sendable));
                    if accepted == sendable {
                        break;
                    }
                }
                let offered = &outgoing[accepted..sendable];
                let taken = if resent {
                    let mut resends = [0u8; N];
                    for (resend, at) in resends.iter_mut().zip(&position[accepted..sendable]) {
                        *resend = round.resends[*at];
                    }
                    transport.send_counted(offered, &resends[..offered.len()])
                } else {
                    transport.send(offered)
                };
                match taken {
                    Ok(taken) => {
                        report.sent += taken as u64;
                        accepted += taken;
                        break;
                    }
                    Err(DatagramError::Closed) => {
                        report.failed += (sendable - accepted) as u64;
                        accepted = sendable;
                    }
                    Err(DatagramError::Failed { .. }) => {
                        report.failed += 1;
                        accepted += 1;
                    }
                    // The transport refused the call ahead of any post and takes nothing until its recovery ran: the round ends with every frame from here on staged, none settled and none failed. At the round's first call that refusal is the one offer made of those frames, so their send sequences go back to their sessions, newest first, and the slots ahead of the first of them keep theirs. Behind a failed call the frames that call offered keep the sequences they took.
                    Err(DatagramError::RecoveryDue) => {
                        if accepted == 0 {
                            let from = position[0];
                            round.restore(sessions, headers, !marks.spent & (!0 << from));
                        }
                        break;
                    }
                }
            }
            if withdrawn {
                round.restore(sessions, headers, !marks.spent);
                marks.spent = round.restage(
                    (crc, ring, endpoint),
                    sessions,
                    headers,
                    marks.held & !marks.spent,
                    report,
                );
                (marks.held, restaged) = (marks.spent, true);
                // A refusal, the one kind that `restage` keeps, has no payload.
                outgoing = [EMPTY; N];
                for (frame, peer) in outgoing.iter_mut().zip(round.peers) {
                    frame.peer = peer;
                }
                continue;
            }
            let (consumed, last) = if accepted < sendable {
                (position[accepted], true)
            } else {
                (pulled, !more)
            };
            if marks.spent != 0 {
                round.settle(sessions, exhausted, marks.spent, consumed);
            }
            return (consumed, last);
        }
    }
}

#[inline(always)]
fn refusal(kind: u8) -> bool {
    kind == Kind::Error as u8 || kind == Kind::PutError as u8
}

struct Marks {
    held: u64,
    spent: u64,
}

/// Encodes a frame whose session has no send sequence left. A refusal is encoded whole, so that a loss can send it under a sequence given back; any other kind, and a refusal the encoder refuses, leaves its kind alone in a zeroed header.
#[cold]
#[inline(never)]
fn encode_unsequenced(
    (crc, body_crc): (crate::storage::Crc32c, u32),
    header: &Header,
    payload: [&[u8]; 2],
    encoded: &mut [u8; HEADER_LEN],
) {
    let kind = header.kind as u8;
    if !refusal(kind) || encode_with_body_crc(crc, header, payload, body_crc, encoded).is_err() {
        encoded.fill(0);
        encoded[KIND_AT] = kind;
    }
}

#[cold]
#[inline(never)]
fn hold_untagged(marks: &mut Marks, at: usize, report: &mut OwnerReport) {
    if marks.held >> at & 1 == 0 {
        marks.held |= 1 << at;
        report.failed += 1;
    }
}

/// Moves the frames at the set bits of `offers` to the front of `outgoing` in their order, each with its header and its place in `position`, and returns their count.
#[inline(always)]
fn offer<'b>(
    outgoing: &mut [Outgoing<'b, '_>],
    position: &mut [usize],
    headers: &'b [[u8; HEADER_LEN]],
    offers: u64,
) -> usize {
    let (mut sendable, mut left) = (0, offers);
    while left != 0 {
        let at = left.trailing_zeros() as usize;
        left &= left - 1;
        if at != sendable {
            outgoing[sendable] = outgoing[at];
        }
        outgoing[sendable].header = &headers[at];
        position[sendable] = at;
        sendable += 1;
    }
    sendable
}

/// What the owner keeps of a send round's frames beside their headers and what the transport reads, by their place in the round.
struct Round<const N: usize> {
    /// Bit `at` is set while the round holds a frame at `at` for a later offer.
    staged: u64,
    peers: [PeerId; N],
    /// The DATA body digest the transfer core cached at the chunk's delivery, when it has one.
    digests: [Option<[u8; DATA_DIGEST_LEN]>; N],
    resends: [u8; N],
}

impl<const N: usize> Round<N> {
    #[inline(always)]
    fn stage(&mut self, at: usize, peer: PeerId, digest: Option<[u8; DATA_DIGEST_LEN]>) {
        self.staged |= 1 << at;
        self.peers[at] = peer;
        self.digests[at] = digest;
    }

    /// Gives the sequences of the staged frames at the set bits of `places` back to their sessions.
    #[cold]
    #[inline(never)]
    fn restore(&self, sessions: &mut Sessions, headers: &[[u8; HEADER_LEN]], places: u64) {
        let mut left = self.staged & places;
        // `Sessions::give_back` takes back only the newest sequence of a session, so the walk runs from the last frame to the first.
        while left != 0 {
            let at = left.ilog2() as usize;
            left &= !(1 << at);
            if let Some(sequence) = raw_sequence(&headers[at]) {
                sessions.give_back(self.peers[at], sequence);
            }
        }
    }

    /// Leaves the round its refusals alone, each under a new sequence and tag or, where its session has none left, marked in the returned bits. `failed` marks the frames that had no tag.
    #[cold]
    #[inline(never)]
    fn restage(
        &mut self,
        (crc, ring, endpoint): (crate::storage::Crc32c, &KeyRing, u32),
        sessions: &mut Sessions,
        headers: &mut [[u8; HEADER_LEN]],
        failed: u64,
        report: &mut OwnerReport,
    ) -> u64 {
        let (mut spent, mut left) = (0, self.staged);
        while left != 0 {
            let at = left.trailing_zeros() as usize;
            left &= left - 1;
            let (peer, encoded) = (self.peers[at], &mut headers[at]);
            let refused = failed >> at & 1 == 0 && refusal(encoded[KIND_AT]);
            let kept = refused
                && match sessions.take_sequence(peer) {
                    Ok(sequence) => {
                        let sealed = parse(crc, &encoded[..], false)
                            .ok()
                            .map(|parsed| Header {
                                sequence,
                                ..parsed.header()
                            })
                            .is_some_and(|header| {
                                seal_into(crc, ring, endpoint, peer, &header, [&[]; 2], encoded)
                            });
                        if !sealed {
                            sessions.give_back(peer, sequence);
                            report.failed += 1;
                        }
                        sealed
                    }
                    Err(SessionReject::Exhausted) => {
                        spent |= 1 << at;
                        true
                    }
                    Err(_) => false,
                };
            if !kept {
                self.staged &= !(1 << at);
                encoded.fill(0);
            }
        }
        spent
    }

    #[cold]
    #[inline(never)]
    fn settle(
        &self,
        sessions: &mut Sessions,
        exhausted: &mut Vec<PeerId>,
        spent: u64,
        consumed: usize,
    ) {
        let mut bits = spent & self.staged;
        while bits != 0 {
            let at = bits.trailing_zeros() as usize;
            bits &= bits - 1;
            if at < consumed && sessions.end_spent(self.peers[at]) {
                exhausted.push(self.peers[at]);
            }
        }
    }
}

/// `keep_refusals` compacts the ERROR and PUT ERROR frames of `outgoing[accepted..sendable]` at the front of that range in their original
/// order, with their positions, and returns the new end of the range.
fn keep_refusals(
    outgoing: &mut [Outgoing<'_, '_>],
    position: &mut [usize],
    (accepted, sendable): (usize, usize),
) -> usize {
    let mut kept = accepted;
    for at in accepted..sendable {
        if outgoing[at]
            .header
            .get(KIND_AT)
            .is_some_and(|kind| refusal(*kind))
        {
            outgoing[kept] = outgoing[at];
            position[kept] = position[at];
            kept += 1;
        }
    }
    kept
}

/// The MAC input of `frame`, encoded in `encoded`: with a cached digest, [`KeyRing::mac_input_digested`] over it, otherwise [`KeyRing::mac_input`], which covers, digests or skips the payload by the frame's kind and writes the digest it computes to `scratch`.
#[inline(always)]
fn mac_input<'s>(
    ring: &KeyRing,
    encoded: &'s [u8; HEADER_LEN],
    (frame, digest): Tagged<'s, '_, '_>,
    outbound: (u32, Direction),
    scratch: &'s mut [u8; DATA_DIGEST_LEN],
) -> Option<MacInput<'s>> {
    let payload = [frame.payload[0].bytes(), frame.payload[1].bytes()];
    match digest {
        Some(digest) => ring.mac_input_digested(
            encoded,
            payload[0].len() + payload[1].len(),
            outbound,
            digest,
        ),
        None => ring.mac_input(frame.peer, encoded, payload, outbound, scratch),
    }
}

/// A frame of a send round, whose header its tag has yet to seal, and its cached body digest.
type Tagged<'s, 'c, 'a> = (&'s Outgoing<'c, 'a>, &'s Option<[u8; DATA_DIGEST_LEN]>);

/// Tags the encoded headers at `group` through the group path's four chains and seals them. A `false` result leaves all four indices in `untagged` for the caller's fallback pass.
#[inline(always)]
fn seal_four(
    ring: &KeyRing,
    endpoint: u32,
    (outgoing, digests): (&[Outgoing<'_, '_>], &[Option<[u8; DATA_DIGEST_LEN]>]),
    headers: &mut [[u8; HEADER_LEN]],
    group: [usize; 4],
) -> bool {
    let [at_a, at_b, at_c, at_d] = group;
    let (sa, sb) = (
        (&outgoing[at_a], &digests[at_a]),
        (&outgoing[at_b], &digests[at_b]),
    );
    let (sc, sd) = (
        (&outgoing[at_c], &digests[at_c]),
        (&outgoing[at_d], &digests[at_d]),
    );
    let Ok([a, b, c, d]) = headers.get_disjoint_mut(group) else {
        return false;
    };
    let mut scratch = [[0; DATA_DIGEST_LEN]; 4];
    let [da, db, dc, dd] = &mut scratch;
    let outbound = (endpoint, Direction::OwnerToClient);
    let (Some(ia), Some(ib), Some(ic), Some(id)) = (
        mac_input(ring, a, sa, outbound, da),
        mac_input(ring, b, sb, outbound, db),
        mac_input(ring, c, sc, outbound, dc),
        mac_input(ring, d, sd, outbound, dd),
    ) else {
        return false;
    };
    let inputs = [
        (sa.0.peer, &ia),
        (sb.0.peer, &ib),
        (sc.0.peer, &ic),
        (sd.0.peer, &id),
    ];
    let Some([ta, tb, tc, td]) = ring.tag_group(inputs) else {
        return false;
    };
    seal(a, ta);
    seal(b, tb);
    seal(c, tc);
    seal(d, td);
    true
}

/// Tags the encoded header of `frame` alone and seals it; false when the frame has no tag.
#[inline]
fn seal_tag(
    ring: &KeyRing,
    endpoint: u32,
    frame: Tagged<'_, '_, '_>,
    encoded: &mut [u8; HEADER_LEN],
) -> bool {
    let mut digest = [0; DATA_DIGEST_LEN];
    let Some(tag) = mac_input(
        ring,
        encoded,
        frame,
        (endpoint, Direction::OwnerToClient),
        &mut digest,
    )
    .and_then(|input| ring.tag(frame.0.peer, &input)) else {
        return false;
    };
    seal(encoded, tag);
    true
}

/// The frames one transport call carries at most; a poll's budget beyond it takes further calls.
const SEND_ROUND: usize = 64;

/// The round length for a batch of at most this many frames left, whose arrays cost an eighth of a full round's to fill.
const SMALL_ROUND: usize = 8;

/// For a `size_hint` upper bound in `SMALL_ROUND + 1..=BATCH_ROUND`, the round fills one quarter as many array slots as a `SEND_ROUND` round.
const BATCH_ROUND: usize = 16;

/// `EMPTY` fills a round's unused `Outgoing` slots.
const EMPTY: Outgoing<'static, 'static> = Outgoing {
    peer: PeerId(0),
    header: &[],
    payload: [Payload::EMPTY, Payload::EMPTY],
};

/// `under_session` uses `u64::MAX` as the header sequence to signal `SessionReject::Exhausted`.
#[inline]
fn under_session(sessions: &mut Sessions, ring: &KeyRing, frame: &mut Out<'_, '_>) -> Option<()> {
    let (owner_nonce, client_nonce) = sessions.nonces(frame.peer)?;
    let principal = ring.principal(frame.peer)?;
    let active = sessions
        .active(frame.peer)
        .filter(|active| active.epoch == frame.epoch)?;
    let sequence = match sessions.take_sequence(active.peer) {
        Ok(sequence) => sequence,
        Err(SessionReject::Exhausted) => u64::MAX,
        Err(_) => return None,
    };
    let header = &mut frame.header;
    header.principal = principal;
    header.key_epoch = ring.epoch();
    header.owner_nonce = owner_nonce;
    header.client_nonce = client_nonce;
    header.sequence = sequence;
    header.epoch = frame.epoch;
    header.datagram_len = (frame.payload[0].len() + frame.payload[1].len()) as u32;
    Some(())
}

/// Encodes `header` with `payload` into `encoded` and tags it under `peer`'s key for `endpoint`; false when the frame failed to encode or tag.
fn seal_into(
    crc: crate::storage::Crc32c,
    ring: &KeyRing,
    endpoint: u32,
    peer: PeerId,
    header: &Header,
    payload: [&[u8]; 2],
    encoded: &mut [u8; HEADER_LEN],
) -> bool {
    if encode(crc, header, payload, encoded).is_err() {
        return false;
    }
    let mut digest = [0; DATA_DIGEST_LEN];
    let Some(tag) = ring
        .mac_input(
            peer,
            encoded,
            payload,
            (endpoint, Direction::OwnerToClient),
            &mut digest,
        )
        .and_then(|input| ring.tag(peer, &input))
    else {
        return false;
    };
    seal(encoded, tag);
    true
}

/// Encodes `header` with `payload`, tags it under `peer`'s key for `endpoint`, and sends it alone.
fn transmit<'a, T: Datagrams<'a>>(
    crc: crate::storage::Crc32c,
    ring: &KeyRing,
    transport: &mut T,
    endpoint: u32,
    peer: PeerId,
    header: &Header,
    payload: [&[u8]; 2],
) -> Sent {
    let mut encoded = [0u8; HEADER_LEN];
    if !seal_into(crc, ring, endpoint, peer, header, payload, &mut encoded) {
        return Sent::Failed;
    }
    let datagram = Outgoing {
        peer,
        header: &encoded,
        payload: [Payload::Inline(payload[0]), Payload::Inline(payload[1])],
    };
    match transport.send(&[datagram]) {
        Ok(0) => Sent::Blocked,
        Ok(_) => Sent::Taken,
        // A transport whose recovery is due took no frame and posted none: the frame waits with its caller for a later poll, behind the recovery.
        Err(DatagramError::RecoveryDue) => Sent::Due,
        Err(_) => Sent::Failed,
    }
}

#[cfg(test)]
thread_local! {
    /// When `FENCE_UNREPORTED` is true, `Owner::withdrawal_event` resets the flag on the next `Withdraw::NewerFence` and suppresses its event for the serving authority.
    pub(super) static FENCE_UNREPORTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(not(test))]
macro_rules! reported {
    ($cause:expr) => {
        Some($cause)
    };
}

#[cfg(test)]
macro_rules! reported {
    ($cause:expr) => {
        match FENCE_UNREPORTED.take() {
            true => None,
            false => Some($cause),
        }
    };
}

use reported;

fn read_session<C, F>(
    serve: &ServeCore,
    requests: &Requests<C, F>,
    sessions: &Sessions,
    id: RequestId,
) -> Option<Session> {
    let (peer, epoch) = serve.session_of(requests, id)?;
    let active = sessions
        .active(peer)
        .filter(|active| active.epoch == epoch)?;
    Some((peer, sessions.nonces(active.peer)?))
}
