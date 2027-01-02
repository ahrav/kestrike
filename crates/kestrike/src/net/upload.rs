//! The client side of PUT: each upload's phases, source slots and outcome.
//!
//! - Phases. [`UploadCore::put`] admits an upload in `Begin`, and PUT BEGIN
//!   is resent until the owner's PUT AUTHORITY names the fill serial
//!   (`Authority`). [`UploadCore::prepare`] then fixes the metadata length,
//!   body length and time to live (`Prepared`), and PUT PREPARE is resent
//!   until PUT READY grants fragments (`Ready`), then again on each retry in
//!   `Ready` and `Received`, which is how a lost PUT RESULT is recovered. A
//!   PUT AUTHORITY of the upload's serial that arrives in `Prepared` restarts
//!   the resend count: the owner holds the PUT while the client awaits PUT
//!   READY.
//!   [`UploadCore::supply_with`] copies each fragment into a source slot, and PUT
//!   DATA leaves only below the grant. Until PUT READY, a fragment below the
//!   count that PREPARE names leaves ahead: its PUT DATA carries `PUT_AHEAD` and
//!   a zero serial, in `Prepared` as in `Ahead`. A receipt covering every fragment
//!   moves the upload to `Received`, which awaits PUT RESULT, the only reply
//!   that publishes.
//! - Outcomes. See [`UploadOutcome`]. A PUT RESULT or PUT ERROR in the same
//!   session still settles an upload its deadline or resends ended
//!   `Unknown`; every other outcome is final.
//! - Replies a conforming owner sends. The owner receipts only fragments it
//!   received, and it can have published from `Prepared` only an upload of no
//!   fragment, so the client drops two frames that its own sends rule out. A
//!   fragment counts as sent once a send took its PUT DATA frame; a report
//!   that the transport left that frame unsent takes the count back, unless
//!   an earlier send of the fragment stood. Each upload counts the fragments
//!   that count as sent from fragment 0 upward without a gap, and a PUT ACK
//!   whose receipt index is above that count is dropped. A PUT RESULT that
//!   meets a `Prepared` upload of one fragment or more, which has sent none,
//!   is dropped too; an upload of no fragment publishes from `Prepared`, and
//!   a PUT RESULT in `Ready` or `Received` publishes on the owner's word,
//!   whatever the count. A dropped frame leaves the upload's phase, base,
//!   grant, slots, retry state and outcome as they were, so a later frame the
//!   owner could send is taken. The count is an upper bound on the run of
//!   fragments from fragment 0 that the transport took: a frame a send took
//!   that then failed to encode or led a failed transport call stays counted,
//!   and its fragment goes out again at the next retry.
//! - Time to live. The owner adds `ttl_ms` to its storage clock and keeps the
//!   expiry in whole seconds, rounded down, so the object may expire up to a
//!   second before `ttl_ms` alone would put it. `prepare` refuses a zero
//!   `ttl_ms`; the owner answers `InvalidRequest` for an expiry at or past
//!   `u32::MAX` seconds. With a `ttl_ms` under 1,000 the expiry can round
//!   down to a second the owner's clock has already reached: the owner then
//!   ends the PREPARE before its reservation with `Expired`, and the upload
//!   ends `Failed(Expired)` with no PUT READY.
//! - Caps. The owner admits the metadata and body lengths together through
//!   its storage admission; a shape whose record layout its storage cannot
//!   hold ends `Failed(TooLarge)`. The owner's total and per-peer PUT shares
//!   bound its uploads at once, and an upload past either ends
//!   `Failed(RequestPressure)`. The session's request slots bound the
//!   uploads in flight, and the source slots bound the fragments held.
//! - Supply order. Every live upload draws its source slots from one free
//!   list. While two or more slots are free, [`UploadCore::supply_with`] admits
//!   any in-range fragment of the right length that the upload does not
//!   hold. The last free slot goes only to the upload's lowest fragment at
//!   or above its receipt base that it holds no slot for; any other fragment
//!   is refused with [`SupplyRefused::Prefix`], which names that index. The
//!   refusal leaves every slot, chain, cursor, due mark and timer as the
//!   supply found them after the reclaim it runs first on an empty free
//!   list. With one source slot, a caller that answers each refusal by
//!   supplying the named index sends the fragments in ascending order, and
//!   each receipt frees the slot for the next one. Whenever every source
//!   slot holds a fragment an undecided upload still needs, the upload that
//!   took the last slot holds a run of fragments starting at its receipt
//!   base; the owner raises its grant above that base once it consumes the
//!   fragments it holds, so that upload's next send below the grant can
//!   advance its base and free a slot. A slot a device still reads parks,
//!   and the first release after the device returns it frees the slot.
//! - Source custody and shutdown. A source slot stays held until the receipt
//!   passes its fragment and no device reads it. Once an upload is decided
//!   or cancelled, every slot it held frees except those a device still
//!   reads, which park until the device returns them.
//!   [`UploadCore::close`] releases an upload only once it is decided and no
//!   device holds its slots, and an `Unknown` upload only after
//!   [`UploadCore::abandon`]. Closing the client hands its transport back
//!   with device references still held, so the caller proves the device's
//!   stop before the arena releases.

use crate::storage::{
    Buffer, CacheVersion, Crc32c, EngineBudget, SourceRange, source_frees, source_writable,
};

use super::client_namespace::{ClientRequest, ClientRequests, IdentityPressure, Left};
use super::datagram::PeerId;
use super::fetch::{FetchCoreError, GAP_WAIT_US, Releases};
use super::frame::{DATA_DIGEST_LEN, Header, Kind, PUT_AHEAD, Status, put_offset, put_pad};
use super::geometry::{FLOWS, FRAGMENT_LEN, FragmentGeometry};
use super::namespace::Operation;
use super::requests::RequestId;
use super::serve::header;
use super::session::Admitted;
use super::slot_index::{Marks, Timers};

/// When bit 0 represents fragment `i + FLOWS`, `OWN_FLOW` selects the receipt bits of fragments `i + FLOWS`, `i + 2 * FLOWS` and so on.
const OWN_FLOW: u64 = 0x0101_0101_0101_0101;

const _: () = assert!(FLOWS == 8, "`OWN_FLOW` has one bit in eight");

const PARKED: u8 = 1;
const ARMED: u8 = 2;
const AHEAD_SLOTS: usize = 4;
/// `UNRESTED` marks a table slot with no filed tag.
const UNRESTED: u32 = u32::MAX;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UploadConfig {
    /// Microseconds a sent BEGIN, PREPARE or PUT CANCEL waits for its reply before the next resend; the interval, from entering `Ready`, the last PREPARE send, or the last ACK that advanced the receipt base, before a `Ready` or `Received` upload resends its PREPARE, in `Ready` with every held fragment the receipt has not passed; the least time between two receipt masks marking one fragment they name as a hole due; and how long the client sleeps before it retries a PUT frame the transport refused or that failed to seal. At least 1: [`Client::initialize`](super::Client::initialize) refuses zero, under which a resend falls due again at each poll with no time passed.
    pub retry_us: u64,
    /// The budget counts resends of BEGIN, PREPARE or PUT CANCEL after the first send. If the owner stays silent through exhaustion, the client reports `NotStarted` if no send call reached any upload frame and `Unknown` otherwise. READY and ACK reset the count; PUT AUTHORITY resets it in `Prepared` when the serial matches the upload.
    pub attempts: u32,
}

/// What the client knows about one upload's effect at the owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UploadOutcome {
    /// This attempt published in the owner's session. A later invalidation,
    /// eviction or expiry of the object leaves the outcome as it is.
    Published,
    /// The owner answered that this attempt did not publish, with its reason.
    Failed(Status),
    /// No send call reached any frame of this upload, so the owner never saw it.
    NotStarted,
    /// A frame may have reached the owner and no reply settled the attempt:
    /// the deadline passed, the resends ran out, the session or its send
    /// sequence refused a send, the session ended, the shard route stopped
    /// admitting the session's tenure, the client closed, or the owner could
    /// not tell. The object may or may not be published.
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrepareRefused {
    Phase,
    Mismatch,
    Ttl,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SupplyRefused {
    NotReady,
    Index,
    Length,
    Slots,
    /// The free list holds its last slot, which goes only to the index this names: the upload's lowest fragment at or above its receipt base that it holds no slot for, always below its fragment count.
    Prefix(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Begin,
    Ahead,
    Authority,
    Prepared,
    Ready,
    Received,
}

/// What the send batch's report finds of the control frames that the batch under way staged for an upload, from [`UploadCore::send_marked`]'s staging to the report that ends it: [`UploadCore::handed`], or [`UploadCore::lost`]. A report follows a staging of the same batch alone, so it never meets the record of an earlier one: a staging that no report follows, as one whose frame failed to encode, leaves its record standing, and the upload's next staging writes over it. An upload that ended keeps its record unread, and a new upload starts with none.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Staged {
    /// No staging waits for a report.
    #[default]
    Reported,
    /// The staging whole, with the upload's `lead` and its retry time as they stood ahead of it: one frame, or a BEGIN with its PREPARE behind it, or that BEGIN alone where the poll's budget ended behind it.
    Frames { lead: bool, retry_us: u64 },
    /// The PREPARE of a pair whose BEGIN a call took or lost, with the upload's retry time as it stood ahead of the staging.
    Prepare { retry_us: u64 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Shape {
    metadata_len: u32,
    body_len: u32,
    ttl_ms: u32,
}

impl Shape {
    fn total(self) -> u64 {
        u64::from(self.metadata_len) + u64::from(self.body_len)
    }

    fn count(self, first: u32) -> u32 {
        FragmentGeometry::cut_fragments(first, self.total()) as u32
    }

    fn range(self, first: u32, index: u32) -> std::ops::Range<u64> {
        FragmentGeometry::cut_fragment(first, index, self.total())
    }

    /// Canonical frames derive `total` from `metadata_len` and `body_len`, so matching lengths imply matching totals.
    fn matches(self, header: &Header) -> bool {
        debug_assert!(
            header.total == u64::from(header.metadata_len) + u64::from(header.body_len),
            "a canonical frame's total follows from its lengths"
        );
        header.metadata_len == self.metadata_len && header.body_len == self.body_len
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct TakesAhead {
    epoch: u64,
    stated: u16,
    larger: u32,
    cut: u16,
}

impl TakesAhead {
    fn of(session: Admitted, ready: &Header) -> Self {
        let stated = formed_ahead(ready.put_ahead);
        Self {
            epoch: session.epoch,
            stated,
            larger: u32::from(stated >> 8).min(session.caps.window),
            cut: ready.cut_ahead,
        }
    }

    fn ahead(&self, shape: Shape, room: u32) -> (u32, u32) {
        let larger = self.larger.min(room);
        let first = FragmentGeometry::ahead_first(self.cut, shape.total());
        match (shape.count(FRAGMENT_LEN), first) {
            (1, _) => (FRAGMENT_LEN, u32::from(sends_ahead(self.stated, 1).0)),
            (2.., Some(first)) if larger > 1 => (first, larger.min(shape.count(first))),
            _ => (FRAGMENT_LEN, 0),
        }
    }
}

#[cfg_attr(test, derive(Debug))]
pub struct Upload {
    peer: PeerId,
    epoch: u64,
    wire: u64,
    key: [u8; 32],
    version: CacheVersion,
    phase: Phase,
    serial: u64,
    shape: Option<Shape>,
    /// The first fragment's length. A PUT READY accepted in `Phase::Prepared` sets `cut` to [`FRAGMENT_LEN`] minus `header.offset`.
    cut: u32,
    ahead: u32,
    lead: bool,
    base: u32,
    /// The count of fragments, from fragment 0 upward and without a gap, that count as sent: a send took each one's DATA frame, and that send or an earlier one stands. A PUT ACK is taken only at or below it and a canonical READY carries receipt index 0, so the receipt base stays at or below it. The count stands on the upload, since the slots below the receipt base free and hold other fragments, and it falls only where a first send is reported unsent.
    sent_prefix: u32,
    /// The fragment count the owner's last READY or ACK admitted; a held fragment at or past it waits for a higher grant.
    grant: u32,
    cancelled: bool,
    abandoned: bool,
    /// The first and last source slots this upload holds, a chain linked through each slot ascending by fragment index.
    first: Option<u32>,
    last: Option<u32>,
    /// The number of source slots on this upload's chain, parked slots included; `supply_with` and `release` keep it equal to the chain's length.
    held: u32,
    /// The held due slot with the lowest fragment index, or `None` while no held slot is due; [`next_data`](UploadCore::next_data) moves it past fragments the receipt passed.
    cursor: Option<u32>,
    due: bool,
    handed: bool,
    /// The count starts at admission and resets on prepare, READY, ACK, PUT AUTHORITY matching the upload's serial in `Prepared`, full receipt or cancel. It counts staged control frames, including the first send, a BEGIN with the PREPARE behind it once, and gives one send back where no call took a frame of a staging that counted one, once for the staging. Its 64-bit width accommodates the first send plus `u32::MAX` resends.
    sends: u64,
    /// What the send batch's report puts back or lets stand of the staging under way.
    staged: Staged,
    retry_us: u64,
    /// The least end of a gap's wait among the held fragments, or `u64::MAX`.
    gap_us: u64,
    deadline_us: u64,
    outcome: Option<UploadOutcome>,
}

impl Upload {
    pub(super) fn peer(&self) -> PeerId {
        self.peer
    }

    pub(super) fn wire(&self) -> u64 {
        self.wire
    }

    #[cfg(test)]
    pub(super) fn key(&self) -> [u8; 32] {
        self.key
    }

    /// The prepared metadata and body lengths, once `prepare` fixed them.
    #[cfg(test)]
    pub(super) fn prepared(&self) -> Option<(u32, u32)> {
        self.shape.map(|shape| (shape.metadata_len, shape.body_len))
    }

    fn fits(&self, header: &Header) -> bool {
        let Some(shape) = self.shape else {
            return false;
        };
        let named = FRAGMENT_LEN - header.offset.min(u64::from(FRAGMENT_LEN)) as u32;
        shape.matches(header)
            && match header.kind {
                Kind::PutReady => {
                    (matches!(self.phase, Phase::Ahead | Phase::Prepared) && self.ahead == 0)
                        || named == self.cut
                }
                Kind::PutAck => header.count == shape.count(self.cut),
                _ => true,
            }
    }

    fn undecided(&self) -> bool {
        self.outcome.is_none()
    }

    fn rests(&self) -> bool {
        self.undecided() && !self.cancelled && self.phase != Phase::Authority
    }

    fn seen(&self) -> (Option<UploadOutcome>, bool, bool) {
        let granted = matches!(self.phase, Phase::Ready | Phase::Received);
        (self.outcome, self.phase == Phase::Authority, granted)
    }

    fn decide(&mut self, outcome: UploadOutcome) {
        if self
            .outcome
            .is_none_or(|known| known == UploadOutcome::Unknown)
        {
            self.outcome = Some(outcome);
            self.due = false;
        }
    }

    fn left(&self) -> Left {
        Left {
            peer: self.peer,
            epoch: self.epoch,
            wire: self.wire,
            key: self.key,
            serial: self.serial,
            status: Status::Cancelled,
            operation: Operation::Put,
        }
    }

    fn uncertain(&self) -> UploadOutcome {
        if self.handed {
            UploadOutcome::Unknown
        } else {
            UploadOutcome::NotStarted
        }
    }

    fn receipt(&mut self, index: u32, now_us: u64, retry_us: u64) {
        self.base = self.base.max(index);
        if self
            .shape
            .is_some_and(|shape| self.base >= shape.count(self.cut))
        {
            self.phase = Phase::Received;
            self.sends = 0;
            self.retry_us = now_us.saturating_add(retry_us);
        }
    }

    /// Whether the upload accepts and sends fragments: undecided, not cancelled, and in `Ready`.
    fn takes_data(&self) -> bool {
        let sends = match self.phase {
            Phase::Ready => true,
            Phase::Ahead | Phase::Prepared => self.ahead != 0,
            Phase::Begin | Phase::Authority | Phase::Received => false,
        };
        self.undecided() && !self.cancelled && sends
    }

    /// Whether a reply is awaited, so the retry timer acts: every phase but `Authority`, where the caller's PREPARE is awaited instead, and always once cancelled.
    fn waits(&self) -> bool {
        self.cancelled || self.phase != Phase::Authority
    }

    /// Whether the outcome lets `close` release the upload: decided other than `Unknown`, or `Unknown` and abandoned.
    fn known(&self) -> bool {
        matches!(self.outcome, Some(outcome) if outcome != UploadOutcome::Unknown) || self.abandoned
    }

    /// Whether every held fragment is unneeded: the upload is decided or cancelled.
    fn releases_all(&self) -> bool {
        !self.undecided() || self.cancelled
    }

    /// The time `tick` next acts on this upload: its deadline while a frame is due or no reply is awaited, else the earlier of its retry and its deadline; `None` once decided.
    fn timer(&self) -> Option<u64> {
        match self.outcome {
            Some(_) => None,
            None if self.waits() && !self.due => {
                Some(self.retry_us.min(self.gap_us).min(self.deadline_us))
            }
            None => Some(self.deadline_us),
        }
    }

    fn frame(&self, now_us: u64) -> Header {
        if self.cancelled {
            return Header {
                allocation: self.serial,
                status: Status::Cancelled as u16,
                ..header(Kind::PutCancel, self.wire, self.key)
            };
        }
        match (self.phase, self.shape) {
            (Phase::Begin, _) | (_, None) => self.begin(now_us),
            (Phase::Ahead, _) if self.lead => self.begin(now_us),
            (_, Some(shape)) => self.lengths(shape),
        }
    }

    fn lengths(&self, shape: Shape) -> Header {
        let cut = if self.ahead == 0 {
            FRAGMENT_LEN
        } else {
            self.cut
        };
        Header {
            flags: if self.phase == Phase::Ahead {
                PUT_AHEAD
            } else {
                0
            },
            allocation: self.serial,
            total: shape.total(),
            metadata_len: shape.metadata_len,
            body_len: shape.body_len,
            count: shape.count(cut),
            grant: self.ahead,
            offset: u64::from(FRAGMENT_LEN - cut),
            remaining_ms: shape.ttl_ms,
            ..header(Kind::PutPrepare, self.wire, self.key)
        }
    }

    fn begin(&self, now_us: u64) -> Header {
        Header {
            offset: self.version.0,
            remaining_ms: self
                .deadline_us
                .saturating_sub(now_us)
                .div_ceil(1_000)
                .clamp(1, u64::from(u32::MAX)) as u32,
            ..header(Kind::PutBegin, self.wire, self.key)
        }
    }
}

/// [`writable`](Self::writable) returns the bytes only while the slot holds no fragment and the buffer has no device reference. A device reference keeps the slot held until the reference ends, so the bytes a device reads stay fixed.
pub struct SourceSlot<'a> {
    buffer: Buffer<'a>,
    /// The zero bytes at the buffer's start that the held fragment's frame carries as its pad.
    pad: u16,
    len: usize,
    holder: Option<(RequestId, u32)>,
    /// Neighbors in the holder's chain; `next` alone links a free slot into the free list.
    prev: Option<u32>,
    next: Option<u32>,
    /// The time before which a receipt mask naming this fragment as a hole resends nothing, unless it shows a loss while `gap` is set.
    guard_us: u64,
    /// Whether `guard_us` ends a gap's wait. The fragment is due from then on.
    gap: bool,
    /// Whether the held fragment waits for a send.
    due: bool,
    /// The sends that took the held fragment's frame, at most `u8::MAX`.
    sends: u8,
    /// Whether the fragment's latest staging raised `sends`, which one at a full count does not: [`UploadCore::unsent`] takes back what the staging added.
    raised: bool,
    /// The crc32c of the held fragment's bytes, as the frame's body crc carries it.
    crc: u32,
    /// When `hash` supplies a digest, `digest` holds the upload session's data digest of the fragment bytes.
    digest: Option<[u8; DATA_DIGEST_LEN]>,
}

impl<'a> SourceSlot<'a> {
    pub(super) fn new(buffer: Buffer<'a>) -> Self {
        Self {
            buffer,
            pad: 0,
            len: 0,
            holder: None,
            prev: None,
            next: None,
            guard_us: 0,
            gap: false,
            due: false,
            sends: 0,
            raised: false,
            crc: 0,
            digest: None,
        }
    }

    pub(super) fn crc(&self) -> u32 {
        self.crc
    }

    pub(super) fn digest(&self) -> Option<&[u8; DATA_DIGEST_LEN]> {
        self.digest.as_ref().filter(|_| self.resends() == 0)
    }

    #[cfg(test)]
    pub(super) fn change(&mut self, at: usize) {
        self.buffer.bytes_mut()[usize::from(self.pad) + at] ^= 1;
    }

    fn repeat(&mut self, now_us: u64, retry_us: u64) {
        self.due = true;
        self.gap = false;
        self.guard_us = now_us.saturating_add(retry_us);
    }

    fn end_gap(&mut self) {
        if std::mem::take(&mut self.gap) {
            self.guard_us = 0;
        }
    }

    /// The sends of the held fragment ahead of the one that took it last.
    pub(super) fn resends(&self) -> u8 {
        self.sends.saturating_sub(1)
    }

    /// The fragment index of a slot on a chain, which always holds one.
    fn index(&self) -> u32 {
        self.holder.map_or(0, |(_, index)| index)
    }

    pub fn writable(&mut self) -> Option<&mut [u8]> {
        source_writable(self.holder.is_some(), self.buffer.device_held())
            .then(|| self.buffer.bytes_mut())
    }

    /// Whether a device reference holds the slot's buffer, for a test
    /// adapter that records NIC custody.
    #[cfg(test)]
    pub(super) fn device_held(&self) -> bool {
        self.buffer.device_held()
    }

    /// The held fragment as its frame carries it behind the header tag: the pad, then the fragment's bytes.
    pub fn piece(&self) -> Option<SourceRange<'_, 'a>> {
        self.holder?;
        self.buffer.source(0..usize::from(self.pad) + self.len)
    }

    /// The held fragment's bytes, which its frame's body crc and tag cover.
    pub(super) fn bytes(&self) -> &[u8] {
        &self.buffer.bytes()[usize::from(self.pad)..][..self.len]
    }
}

pub(crate) fn formed_ahead(put_ahead: u16) -> u16 {
    if put_ahead & 0xFF != 0 { put_ahead } else { 0 }
}

/// The first flag covers DATA of a one-fragment upload and the second covers PREPARE: each frame then leaves with BEGIN.
pub(crate) fn sends_ahead(formed: u16, fragments: u32) -> (bool, bool) {
    let single = formed & 0xFF != 0 && fragments == 1;
    (single, single || formed >> 8 != 0 && fragments >= 2)
}

/// The data digest and the crc32c of a fragment.
type Hashed = ([u8; DATA_DIGEST_LEN], u32);

/// The client's uploads: their timers, due frames and source slots.
///
/// - A slot on the free list holds no fragment and no device reference; every other slot is on the chain of the upload whose fragment it holds, ascending by index.
/// - The event that leaves a held slot unneeded, a receipt past its fragment or its upload's decision or cancel, frees it unless a device still reads it, which sets the `PARKED` bit of `pending` until a later release frees it.
/// - `timers` holds, by table slot, the time `tick` next acts on each undecided upload, and no timer elsewhere.
/// - `marked` names every upload with a control frame due, and `data` every upload that may hold a due fragment below its grant.
/// - [`rest`](UploadCore::rest) stores the caller's tag in `rested` at the upload's table slot. The core moves the tag to `woken` on the first subsequent upload change caused by a reply, timer, send refusal, or session end. [`drain_rested`](UploadCore::drain_rested) returns the queued tags and clears `woken`.
pub struct UploadCore<'a> {
    config: UploadConfig,
    /// The release board of the namespace the core was built from, and that namespace's number on it.
    releases: &'a Releases,
    board: u64,
    crc: Crc32c,
    slots: Box<[SourceSlot<'a>]>,
    /// The head of the list of slots that hold no fragment; a held slot is on its upload's chain instead.
    free: Option<u32>,
    /// `live` contains admitted upload table slots in ascending order until release.
    live: Vec<u16>,
    /// Each table slot's upload timer; a slot that holds no undecided upload carries none.
    timers: Timers,
    /// One bit per table slot, set for every upload with a control frame due; `poll` clears a bit whose upload has none.
    marked: Marks,
    /// One bit per table slot, set for every upload that may have a fragment due below its grant; `data` clears a bit whose upload has none.
    data: Marks,
    /// The table slot where the next `poll` starts its scan: one past the last slot a send left, so uploads share a short budget in turn.
    cursor: u32,
    /// The table slot where the next `data` starts its pass, so uploads share the turn's DATA sends in turn.
    data_cursor: u32,
    /// Scratch for [`data`](Self::data): the table slots of the uploads that staged a fragment in its last pass.
    runnable: Box<[u16]>,
    /// The `PARKED` bit in `pending` signals that device references or staged frames may keep upload slots from being reclaimed. `tick` retries release until it reclaims those slots.
    pending: u8,
    takes_ahead: TakesAhead,
    /// `rested[slot]` is the tag filed for the upload in table slot `slot`, or [`UNRESTED`].
    rested: Box<[u32]>,
    /// `woken` queues moved tags until [`drain_rested`](UploadCore::drain_rested) returns them.
    woken: Vec<u32>,
    /// RESULT frames an upload accepted and decided on.
    #[cfg(test)]
    results: u64,
}

impl<'a> UploadCore<'a> {
    /// RESULT frames uploads have accepted since the core was built.
    #[cfg(test)]
    pub(super) fn results(&self) -> u64 {
        self.results
    }

    /// `charge` budgets one live index entry, one runnable entry, one timer, two due bits, one filed tag, and one woken tag per request slot.
    pub fn charge(slots: u32) -> usize {
        2 * slots as usize * size_of::<u16>()
            + 2 * slots as usize * size_of::<u32>()
            + Timers::charge(slots)
            + 2 * Marks::charge(slots)
    }

    /// `new` charges `budget` [`charge`](Self::charge) bytes.
    ///
    /// # Errors
    ///
    /// `Paired` when `requests` already serves an upload core, `Sources` when `slots` holds more than the 65,536 source slots a staged frame's `u16` slot index names, or `Budget`; `budget` and `requests` are unchanged on every error.
    pub fn new(
        config: UploadConfig,
        mut slots: Box<[SourceSlot<'a>]>,
        requests: &mut ClientRequests<'a>,
        budget: &mut EngineBudget,
    ) -> Result<Self, FetchCoreError> {
        if requests.serves(Operation::Put) {
            return Err(FetchCoreError::Paired);
        }
        // `stage` hands `send` each slot's index as a `u16`.
        if slots.len() > usize::from(u16::MAX) + 1 {
            return Err(FetchCoreError::Sources { count: slots.len() });
        }
        let table = requests.table().slots();
        budget
            .charge(Self::charge(table))
            .map_err(FetchCoreError::Budget)?;
        requests.serve(Operation::Put);
        let count = slots.len() as u32;
        for (at, slot) in (0..).zip(slots.iter_mut()) {
            slot.next = (at + 1 < count).then_some(at + 1);
        }
        let releases = requests.releases();
        Ok(Self {
            config,
            releases,
            board: releases.board(),
            crc: Crc32c::detect(),
            slots,
            free: (count > 0).then_some(0),
            live: Vec::with_capacity(table as usize),
            timers: Timers::new(table),
            marked: Marks::new(table),
            data: Marks::new(table),
            cursor: 0,
            data_cursor: 0,
            runnable: vec![0; table as usize].into_boxed_slice(),
            pending: 0,
            takes_ahead: TakesAhead::default(),
            rested: vec![UNRESTED; table as usize].into_boxed_slice(),
            woken: Vec::with_capacity(table as usize),
            #[cfg(test)]
            results: 0,
        })
    }

    /// The core requires the `ClientRequests` namespace used at construction; a pairing mismatch panics.
    fn check_pair(&self, requests: &ClientRequests<'_>) {
        assert!(
            std::ptr::eq(self.releases, requests.releases()) && self.board == self.releases.board(),
            "an upload core runs over the namespace it was built from"
        );
    }

    pub(super) fn owner_takes(&mut self, session: Admitted, ready: &Header) {
        self.takes_ahead = TakesAhead::of(session, ready);
    }

    #[cfg(test)]
    pub(super) fn reread(&mut self, read: fn(u16) -> u16) {
        let takes = &mut self.takes_ahead;
        takes.stated = read(takes.stated);
        takes.larger = u32::from(takes.stated >> 8);
    }

    pub(super) fn holds_share(
        &self,
        requests: &ClientRequests<'_>,
        session: Admitted,
        get_waits: bool,
    ) -> bool {
        let share = self.share(session.epoch);
        let (table, uploads) = (requests.table(), self.live.len() as u32);
        let slots = session.caps.slots.min(table.slots()).min(table.peer_cap());
        let live = table.census().live();
        let last = (get_waits || live > uploads) && live + 1 >= slots;
        share > 0 && (uploads >= share || last && uploads >= slots.div_ceil(2))
    }

    pub(super) fn share(&self, epoch: u64) -> u32 {
        match self.takes_ahead.epoch == epoch {
            true => u32::from(self.takes_ahead.stated & 0xFF).saturating_sub(1),
            false => 0,
        }
    }

    fn uploads<'r>(&'r self, requests: &'r ClientRequests<'_>) -> impl Iterator<Item = &'r Upload> {
        self.live.iter().filter_map(|&slot| {
            requests
                .table()
                .live_id(u32::from(slot))
                .and_then(|id| requests.upload(id))
        })
    }

    pub(super) fn slots(&self) -> &[SourceSlot<'a>] {
        &self.slots
    }

    /// Upload `id`'s send count.
    #[cfg(test)]
    pub(super) fn sends(requests: &ClientRequests<'_>, id: RequestId) -> Option<u64> {
        Some(requests.upload(id)?.sends)
    }

    /// Sets upload `id`'s send count to `sends`, so a test reaches the count's limit without that many sends, and leaves the upload's timer as it is.
    #[cfg(test)]
    pub(super) fn seed_sends(requests: &mut ClientRequests<'_>, id: RequestId, sends: u64) {
        if let Some(upload) = requests.upload_mut(id) {
            upload.sends = sends;
        }
    }

    /// Admitted uploads not yet released, for a test that bounds them.
    #[cfg(test)]
    pub(super) fn live(&self) -> usize {
        self.live.len()
    }

    /// Upload `id`'s record with the source slots it holds and their bytes, its timer, its due marks and the free list head, for a test that compares an upload's whole state across one input.
    #[cfg(test)]
    pub(super) fn snapshot(&self, requests: &ClientRequests<'_>, id: RequestId) -> String {
        let held: Vec<_> = self
            .slots
            .iter()
            .filter(|slot| slot.holder.is_some_and(|(holder, _)| holder == id))
            .map(|slot| {
                let (holder, len, prev, next) = (slot.holder, slot.len, slot.prev, slot.next);
                let (guard_us, due, crc) = (slot.guard_us, slot.due, slot.crc);
                (
                    holder,
                    len,
                    prev,
                    next,
                    guard_us,
                    due,
                    slot.sends,
                    crc,
                    slot.bytes().to_vec(),
                )
            })
            .collect();
        format!(
            "{:?} {held:?} timer {:?} marked {} data {} free {:?}",
            requests.upload(id),
            self.timers.get(usize::from(id.slot())),
            self.marked.contains(id.slot()),
            self.data.contains(id.slot()),
            self.free,
        )
    }

    /// The source slots, for a test that probes `writable` while a device reads them.
    #[cfg(test)]
    pub(super) fn slots_mut(&mut self) -> &mut [SourceSlot<'a>] {
        &mut self.slots
    }

    /// Starts an upload of `key` whose BEGIN names cache `version`; [`Client::put`](super::Client::put) states how the owner's coverage judges a version, 0 included.
    pub fn put(
        &mut self,
        requests: &mut ClientRequests<'_>,
        session: Admitted,
        key: [u8; 32],
        version: CacheVersion,
        now_us: u64,
        wait_us: u64,
    ) -> Result<RequestId, IdentityPressure> {
        self.check_pair(requests);
        let id = requests.admit(session.peer, session.caps.slots, |wire| {
            ClientRequest::Put(Upload {
                peer: session.peer,
                epoch: session.epoch,
                wire,
                key,
                version,
                phase: Phase::Begin,
                serial: 0,
                shape: None,
                cut: FRAGMENT_LEN,
                ahead: 0,
                lead: false,
                base: 0,
                sent_prefix: 0,
                grant: 0,
                cancelled: false,
                abandoned: false,
                first: None,
                last: None,
                held: 0,
                cursor: None,
                due: true,
                handed: false,
                sends: 0,
                staged: Staged::Reported,
                retry_us: now_us,
                gap_us: u64::MAX,
                deadline_us: now_us.saturating_add(wait_us),
                outcome: None,
            })
        })?;
        self.rested[usize::from(id.slot())] = UNRESTED;
        let at = self.live.partition_point(|&slot| slot < id.slot());
        self.live.insert(at, id.slot());
        // A new upload's BEGIN is due, so `tick` acts on it next at its deadline.
        self.timers
            .set(usize::from(id.slot()), Some(now_us.saturating_add(wait_us)));
        self.marked.set(id.slot());
        Ok(id)
    }

    pub fn prepare(
        &mut self,
        requests: &mut ClientRequests<'_>,
        id: RequestId,
        metadata_len: u32,
        body_len: u32,
        ttl_ms: u32,
    ) -> Result<(), PrepareRefused> {
        self.check_pair(requests);
        let asks = requests
            .upload(id)
            .is_some_and(|upload| upload.shape.is_none());
        let room = match asks && self.takes_ahead.larger > 1 {
            true => self.window_room(requests),
            false => 0,
        };
        let upload = requests
            .upload_mut(id)
            .filter(|upload| upload.undecided() && !upload.cancelled)
            .ok_or(PrepareRefused::Phase)?;
        let shape = Shape {
            metadata_len,
            body_len,
            ttl_ms,
        };
        let takes = Some(self.takes_ahead).filter(|takes| takes.epoch == upload.epoch);
        let takes = takes.unwrap_or_default();
        let (cut, ahead) = match self.slots.len() {
            0..AHEAD_SLOTS => (FRAGMENT_LEN, 0),
            _ => takes.ahead(shape, room),
        };
        let fragments = shape.count(FRAGMENT_LEN);
        let (_, lengths) = sends_ahead(takes.stated, fragments);
        let early = ahead != 0 || (lengths && fragments >= 2);
        match (upload.phase, upload.shape) {
            (Phase::Begin, _) if !early => Err(PrepareRefused::Phase),
            (_, Some(prepared)) if prepared == shape => Ok(()),
            (_, Some(_)) => Err(PrepareRefused::Mismatch),
            _ if ttl_ms == 0 => Err(PrepareRefused::Ttl),
            _ => {
                upload.shape = Some(shape);
                upload.ahead = ahead;
                upload.cut = cut;
                upload.grant = ahead;
                upload.lead = upload.phase == Phase::Begin && upload.due;
                upload.phase = match upload.phase {
                    Phase::Begin => Phase::Ahead,
                    _ => Phase::Prepared,
                };
                upload.due = true;
                upload.sends = 0;
                self.timers.set(usize::from(id.slot()), upload.timer());
                self.marked.set(id.slot());
                Ok(())
            }
        }
    }

    fn window_room(&self, requests: &mut ClientRequests<'_>) -> u32 {
        let mut held = 0;
        for slot in 0..requests.table().high_water() {
            let Some((_, upload)) = requests.live_upload_mut(slot) else {
                continue;
            };
            match upload.phase {
                _ if !upload.undecided() => {}
                Phase::Prepared => return 0,
                Phase::Ahead => held += upload.ahead,
                _ => {}
            }
        }
        (self.slots.len() as u32 / 2).saturating_sub(held)
    }

    /// The lowest fragment index at or above `upload`'s receipt base that it holds no slot for: its chain ascends by index, so the walk skips the parked slots below the base and stops at the first gap in the run from the base.
    fn wanted(slots: &[SourceSlot<'_>], upload: &Upload) -> u32 {
        let mut wanted = upload.base;
        let mut at = upload.first;
        while let Some(here) = at {
            let index = slots[here as usize].index();
            if index > wanted {
                break;
            }
            if index == wanted {
                wanted += 1;
            }
            at = slots[here as usize].next;
        }
        wanted
    }

    #[cfg(test)]
    pub fn supply(
        &mut self,
        requests: &mut ClientRequests<'_>,
        id: RequestId,
        index: u32,
        bytes: &[u8],
    ) -> Result<usize, SupplyRefused> {
        self.supply_with(requests, id, index, bytes, |_, _, _| None)
    }

    /// `hash` receives the upload's epoch, its wire ID and the slot's bytes for the fragment. `Some` states that `hash` copied `bytes` to the slot; on `None` the core copies them.
    pub(super) fn supply_with(
        &mut self,
        requests: &mut ClientRequests<'_>,
        id: RequestId,
        index: u32,
        bytes: &[u8],
        hash: impl FnOnce(u64, u64, &mut [u8]) -> Option<Hashed>,
    ) -> Result<usize, SupplyRefused> {
        self.check_pair(requests);
        // Events free every slot no device reads once its upload no longer needs it, so only a parked slot can still be freed here.
        if self.free.is_none() && self.pending & PARKED != 0 {
            self.reclaim(requests);
        }
        let Self { slots, free, .. } = self;
        let upload = requests
            .upload_mut(id)
            .filter(|upload| upload.takes_data())
            .ok_or(SupplyRefused::NotReady)?;
        let shape = upload.shape.ok_or(SupplyRefused::NotReady)?;
        if index < upload.base || index >= shape.count(upload.cut) {
            return Err(SupplyRefused::Index);
        }
        if upload.phase != Phase::Ready && index >= upload.ahead {
            return Err(SupplyRefused::NotReady);
        }
        let mut after = upload.last;
        let mut above = 0;
        while let Some(at) = after.filter(|&at| slots[at as usize].index() >= index) {
            if slots[at as usize].index() == index {
                return Err(SupplyRefused::Index);
            }
            above += 1;
            after = slots[at as usize].prev;
        }
        let range = shape.range(upload.cut, index);
        if bytes.len() as u64 != range.end - range.start {
            return Err(SupplyRefused::Length);
        }
        let pad = put_pad(put_offset(range.start, upload.cut), shape.count(upload.cut));
        let at = free.ok_or(SupplyRefused::Slots)?;
        // The last free slot goes only to the fragment the receipt base waits for, so whenever every slot is full the upload that took the last one holds its base fragment.
        if slots[at as usize].next.is_none() {
            // Reserving the last free source slot for an upload that has received READY prevents uploads awaiting READY from occupying every slot.
            if upload.phase != Phase::Ready {
                return Err(SupplyRefused::Slots);
            }
            debug_assert_eq!(
                std::iter::successors(upload.first, |&at| slots[at as usize].next).count(),
                upload.held as usize,
                "`held` counts the upload's chain"
            );
            // The chain's indices strictly increase. When its first slot is at or above the base, its `held - above` slots below `index` cover the run from the base to `index` exactly when they number `index - base`, which makes `index` the wanted index.
            let from_base = upload
                .first
                .is_none_or(|first| slots[first as usize].index() >= upload.base);
            if from_base && upload.held - above == index - upload.base {
                debug_assert_eq!(Self::wanted(slots, upload), index);
            } else {
                let wanted = Self::wanted(slots, upload);
                if index != wanted {
                    return Err(SupplyRefused::Prefix(wanted));
                }
            }
        }
        self.fill(upload, id, index, (pad, bytes), (at, after), hash)
    }

    /// Writes `pad` zero bytes and then `bytes` into free slot `at`, keeps the crc32c of `bytes` and links the slot into `upload`'s chain after `after`, once `supply_with`'s checks admitted fragment `index`.
    ///
    /// # Errors
    ///
    /// - The method returns `SupplyRefused::Slots` and preserves all state while a device still reads slot `at`'s buffer.
    #[inline(never)]
    fn fill(
        &mut self,
        upload: &mut Upload,
        id: RequestId,
        index: u32,
        (pad, bytes): (usize, &[u8]),
        (at, after): (u32, Option<u32>),
        hash: impl FnOnce(u64, u64, &mut [u8]) -> Option<Hashed>,
    ) -> Result<usize, SupplyRefused> {
        let Self {
            slots, free, crc, ..
        } = self;
        let slot = &mut slots[at as usize];
        let target = slot.writable().ok_or(SupplyRefused::Slots)?;
        let (zeros, target) = target.split_at_mut(pad);
        zeros.fill(0);
        let target = &mut target[..bytes.len()];
        let (sum, digest) = match hash(upload.epoch, upload.wire, target) {
            Some((digest, sum)) => (sum, Some(digest)),
            None => {
                let mut running = crc.start();
                running.update_and_copy(bytes, target);
                (running.finish(), None)
            }
        };
        *free = slot.next;
        let before = after.map_or(upload.first, |after| slots[after as usize].next);
        let slot = &mut slots[at as usize];
        // A pad is below `FRAGMENT_LEN`.
        slot.pad = pad as u16;
        slot.len = bytes.len();
        slot.holder = Some((id, index));
        upload.held += 1;
        slot.prev = after;
        slot.next = before;
        slot.guard_us = 0;
        slot.gap = false;
        slot.due = true;
        slot.sends = 0;
        slot.crc = sum;
        slot.digest = digest;
        match after {
            Some(after) => slots[after as usize].next = Some(at),
            None => upload.first = Some(at),
        }
        match before {
            Some(before) => slots[before as usize].prev = Some(at),
            None => upload.last = Some(at),
        }
        if upload
            .cursor
            .is_none_or(|cursor| slots[cursor as usize].index() > index)
        {
            upload.cursor = Some(at);
        }
        self.mark_data(id.slot(), upload);
        Ok(bytes.len())
    }

    /// Refuses further input to upload `id`, stops its resends and queues PUT CANCEL, resent alone until the owner answers; an upload no send call reached ends `NotStarted` at once. Its held slots free, or wait for the device. A cancel of an upload already cancelled changes nothing, so the queued CANCEL keeps its resend count and interval.
    pub fn cancel(&mut self, requests: &mut ClientRequests<'_>, id: RequestId) {
        self.check_pair(requests);
        let Some(upload) = requests
            .upload_mut(id)
            .filter(|upload| upload.undecided() && !upload.cancelled)
        else {
            return;
        };
        let slot = id.slot();
        if upload.handed {
            upload.cancelled = true;
            upload.gap_us = u64::MAX;
            upload.due = true;
            upload.sends = 0;
            self.marked.set(slot);
        } else {
            upload.decide(UploadOutcome::NotStarted);
        }
        self.touch(slot);
        self.timers.set(usize::from(slot), upload.timer());
        self.pending |= PARKED * u8::from(Self::release(&mut self.slots, &mut self.free, upload));
    }

    /// On success, `rest` replaces the upload's pending tag. The next `touch` for that slot queues the tag for `drain_rested`.
    pub fn rest(&mut self, requests: &ClientRequests<'_>, id: RequestId, tag: u32) -> bool {
        self.check_pair(requests);
        let files = tag != UNRESTED && requests.upload(id).is_some_and(Upload::rests);
        if files {
            self.rested[usize::from(id.slot())] = tag;
        }
        files
    }

    pub fn drain_rested(&mut self, mut each: impl FnMut(u32)) {
        for tag in self.woken.drain(..) {
            each(tag);
        }
    }

    #[inline]
    fn touch(&mut self, slot: u16) {
        let tag = std::mem::replace(&mut self.rested[usize::from(slot)], UNRESTED);
        if tag != UNRESTED {
            self.woken.push(tag);
        }
    }

    #[cfg(test)]
    pub(super) fn idle(&self, requests: &ClientRequests<'_>, id: RequestId, supplied: u32) -> bool {
        requests.upload(id).is_some_and(|upload| {
            let full = (upload.shape).is_some_and(|shape| supplied >= shape.count(upload.cut));
            upload.rests() && (!upload.takes_data() || full)
        })
    }

    /// Lets `close` release an upload whose outcome is `Unknown`; false for any other outcome.
    pub fn abandon(&mut self, requests: &mut ClientRequests<'_>, id: RequestId) -> bool {
        self.check_pair(requests);
        let Some(upload) = requests
            .upload_mut(id)
            .filter(|upload| upload.outcome == Some(UploadOutcome::Unknown))
        else {
            return false;
        };
        upload.abandoned = true;
        true
    }

    /// Frees `upload`'s slots below its receipt base, or every slot once it is decided or cancelled, except the slots a device still reads, and returns whether any such slot stays held.
    fn release(slots: &mut [SourceSlot<'_>], free: &mut Option<u32>, upload: &mut Upload) -> bool {
        let all = upload.releases_all();
        let mut parked = false;
        let mut next = upload.first;
        while let Some(at) = next {
            let slot = &mut slots[at as usize];
            next = slot.next;
            let retention_ended = all || slot.index() < upload.base;
            if !source_frees(retention_ended, slot.buffer.device_held()) {
                // The chain ascends by index, so the first retained slot ends the walk; a device-held slot whose retention ended parks.
                if !retention_ended {
                    break;
                }
                parked = true;
                continue;
            }
            let prev = slot.prev;
            slot.holder = None;
            upload.held -= 1;
            slot.due = false;
            slot.prev = None;
            slot.next = *free;
            *free = Some(at);
            match prev {
                Some(prev) => slots[prev as usize].next = next,
                None => upload.first = next,
            }
            match next {
                Some(next) => slots[next as usize].prev = prev,
                None => upload.last = prev,
            }
            if upload.cursor == Some(at) {
                upload.cursor = first_due(slots, next);
            }
        }
        parked
    }

    pub fn outcome(&self, requests: &ClientRequests<'_>, id: RequestId) -> Option<UploadOutcome> {
        self.check_pair(requests);
        requests.upload(id)?.outcome
    }

    /// The first fragment's length of upload `id` while [`supply_with`](Self::supply_with) takes its fragments; `None` otherwise.
    pub fn first(&self, requests: &ClientRequests<'_>, id: RequestId) -> Option<u32> {
        let upload = requests.upload(id)?;
        upload.takes_data().then_some(upload.cut)
    }

    /// Upload `id`'s fill serial, cumulative receipt base and grant, for a
    /// test adapter that records them as observations.
    #[cfg(test)]
    pub(super) fn receipt(
        &self,
        requests: &ClientRequests<'_>,
        id: RequestId,
    ) -> Option<(u64, u32, u32)> {
        let upload = requests.upload(id)?;
        Some((upload.serial, upload.base, upload.grant))
    }

    /// Releases upload `id` once its outcome is known and no slot it held stays with the device; an `Unknown` upload waits for [`abandon`](Self::abandon).
    pub fn close(&mut self, requests: &mut ClientRequests<'_>, id: RequestId) -> bool {
        self.check_pair(requests);
        let decided = requests.upload_mut(id).is_some_and(|upload| {
            self.pending |=
                PARKED * u8::from(Self::release(&mut self.slots, &mut self.free, upload));
            upload.known() && upload.first.is_none()
        });
        let released = decided && requests.release(id);
        if released && let Ok(at) = self.live.binary_search(&id.slot()) {
            self.live.remove(at);
        }
        released
    }

    /// Retries the release of every upload's unneeded slots, for slots whose device reference has since ended.
    fn reclaim(&mut self, requests: &mut ClientRequests<'_>) {
        let mut parked = false;
        for &slot in &self.live {
            if let Some((_, upload)) = requests.live_upload_mut(u32::from(slot)) {
                parked |= Self::release(&mut self.slots, &mut self.free, upload);
            }
        }
        self.pending = self.pending & !PARKED | (PARKED * u8::from(parked));
    }

    /// The lowest due fragment of `upload` below its grant, with its slot, moving the cursor past fragments the receipt passed.
    fn next_data(&mut self, upload: &mut Upload) -> Option<(u32, u32)> {
        while let Some(at) = upload.cursor {
            let slot = &self.slots[at as usize];
            let index = slot.index();
            if index >= upload.base {
                return (index < upload.grant).then_some((index, at));
            }
            upload.cursor = first_due(&self.slots, slot.next);
        }
        None
    }

    /// The lowest due fragment index of `upload` the receipt has not passed; the caller applies the grant.
    fn due_from(&self, upload: &Upload) -> Option<u32> {
        let mut at = upload.cursor;
        while let Some(slot) = at {
            let entry = &self.slots[slot as usize];
            let index = entry.index();
            if index >= upload.base {
                return Some(index);
            }
            at = first_due(&self.slots, entry.next);
        }
        None
    }

    /// Marks table slot `slot` for `data` while its upload has a fragment to send below the grant.
    fn mark_data(&mut self, slot: u16, upload: &mut Upload) {
        if upload.takes_data() && self.next_data(upload).is_some() {
            self.data.set(slot);
        }
    }

    /// Stages at most `budget` PUT DATA frames: one pass over the uploads with a fragment due, from the cursor, stages one fragment each, and further passes over the uploads that staged share the rest of the budget in turn. `send` seals and stages a frame from the slot it names, or returns false for a send the session or sequence refused, which ends the upload.
    pub fn data(
        &mut self,
        requests: &mut ClientRequests<'_>,
        budget: usize,
        mut send: impl FnMut(u64, Header, u16, &SourceSlot<'a>) -> bool,
    ) -> usize {
        self.check_pair(requests);
        if budget == 0 {
            return 0;
        }
        let slots = requests.table().slots();
        let (mut staged, mut visited, mut from) = (0, 0, self.data_cursor);
        let mut runnable = 0;
        // Visits marked slots in slot order from the cursor, wrapping, until every slot is passed once; the cursor stays on the first marked slot the budget left unvisited.
        while visited < slots {
            let Some(at) = self.data.next(from) else {
                break;
            };
            visited += if at >= from {
                at - from + 1
            } else {
                at + slots - from + 1
            };
            if visited > slots {
                break;
            }
            if staged == budget {
                self.data_cursor = at;
                break;
            }
            from = if at + 1 < slots { at + 1 } else { 0 };
            self.data_cursor = from;
            let slot = at as u16;
            if self.stage(requests, slot, &mut send) {
                staged += 1;
                self.runnable[runnable] = slot;
                runnable += 1;
            } else {
                self.data.remove(slot);
            }
        }
        while staged < budget && runnable > 0 {
            let mut kept = 0;
            for read in 0..runnable {
                if staged == budget {
                    break;
                }
                let slot = self.runnable[read];
                if self.stage(requests, slot, &mut send) {
                    staged += 1;
                    self.runnable[kept] = slot;
                    kept += 1;
                } else {
                    self.data.remove(slot);
                }
            }
            runnable = kept;
        }
        staged
    }

    /// Stages the next due fragment of the upload in table slot `slot`, or returns false when it has none below its grant or the send refused it. A fragment whose frame the send took counts as sent from here, and the upload's count of sent fragments passes it once every fragment below it counts too.
    #[inline(always)]
    fn stage(
        &mut self,
        requests: &mut ClientRequests<'_>,
        slot: u16,
        send: &mut impl FnMut(u64, Header, u16, &SourceSlot<'a>) -> bool,
    ) -> bool {
        let Some((_, upload)) = requests
            .live_upload_mut(u32::from(slot))
            .filter(|(_, upload)| upload.takes_data())
        else {
            return false;
        };
        let (Some(shape), Some((index, at))) = (upload.shape, self.next_data(upload)) else {
            return false;
        };
        let source = &self.slots[at as usize];
        let (flags, allocation) = match upload.phase {
            Phase::Ready => (0, upload.serial),
            _ => (PUT_AHEAD, 0),
        };
        let header = Header {
            flags,
            allocation,
            total: shape.total(),
            metadata_len: shape.metadata_len,
            body_len: shape.body_len,
            count: shape.count(upload.cut),
            index,
            offset: put_offset(shape.range(upload.cut, index).start, upload.cut),
            datagram_len: source.len as u32,
            ..header(Kind::PutData, upload.wire, upload.key)
        };
        if !send(upload.epoch, header, at as u16, source) {
            // The frames this turn staged before the refusal still read the upload's slots, so their release waits for the next tick.
            upload.decide(upload.uncertain());
            self.touch(slot);
            self.timers.set(usize::from(slot), upload.timer());
            self.pending |= PARKED * u8::from(upload.first.is_some());
            return false;
        }
        let taken = &mut self.slots[at as usize];
        taken.due = false;
        taken.raised = taken.sends < u8::MAX;
        taken.sends += u8::from(taken.raised);
        // The count passes this fragment where it is the next one, and behind it each sent fragment that follows with no gap.
        let mut next = Some(at);
        while let Some(here) = next {
            let held = &self.slots[here as usize];
            if held.index() != upload.sent_prefix || held.sends == 0 {
                break;
            }
            upload.sent_prefix += 1;
            next = held.next;
        }
        upload.cursor = first_due(&self.slots, self.slots[at as usize].next);
        true
    }

    /// Returns a staged DATA frame that no call took to due, from source slot `slot`, and leaves the fragment and its upload as they stood ahead of the staging: the fragment's count of sends loses what the staging added, which is nothing at a full count, and where that send was the fragment's first, the fragment no longer counts as sent and the upload's count falls to the fragment's index where it stood above it. A resend that no call took keeps the count of the sends that stood, so the fragment's next send tells the transport of those and of no other. The caller reports within the send batch that staged the frame: a report made later would take back the count of a send that stood, and the owner's receipt of that fragment would be dropped until the fragment goes out again.
    pub fn unsent(&mut self, requests: &mut ClientRequests<'_>, slot: u16) {
        self.check_pair(requests);
        let at = u32::from(slot);
        let Some((id, index)) = self.slots.get(at as usize).and_then(|slot| slot.holder) else {
            return;
        };
        self.slots[at as usize].due = true;
        let Some(upload) = requests.upload_mut(id) else {
            return;
        };
        let held = &mut self.slots[at as usize];
        if std::mem::take(&mut held.raised) {
            held.sends -= 1;
            if held.sends == 0 {
                upload.sent_prefix = upload.sent_prefix.min(index);
            }
        }
        if upload
            .cursor
            .is_none_or(|cursor| self.slots[cursor as usize].index() > index)
        {
            upload.cursor = Some(at);
        }
        self.mark_data(id.slot(), upload);
    }

    pub fn receive(
        &mut self,
        requests: &mut ClientRequests<'_>,
        session: Admitted,
        header: &Header,
        now_us: u64,
    ) -> bool {
        self.check_pair(requests);
        let Some((id, upload)) = requests
            .route_upload_mut(session.peer, header.request)
            .filter(|(_, upload)| {
                upload.epoch == session.epoch
                    && upload.key == header.key
                    && (upload.undecided() || upload.outcome == Some(UploadOutcome::Unknown))
            })
            .filter(|(_, upload)| {
                matches!(upload.phase, Phase::Begin | Phase::Ahead)
                    || header.allocation == 0
                    || header.allocation == upload.serial
            })
        else {
            Self::ended(requests, session, header);
            return false;
        };
        let retry_us = self.config.retry_us;
        let settled = !upload.undecided();
        let seen = upload.seen();
        let mut follows = false;
        match (header.kind, upload.phase) {
            _ if settled && !matches!(header.kind, Kind::PutResult | Kind::PutError) => {
                Self::ended(requests, session, header);
                return false;
            }
            (Kind::PutAuthority, Phase::Begin) => {
                upload.serial = header.allocation;
                upload.phase = Phase::Authority;
                upload.due = upload.cancelled;
                upload.handed = true;
            }
            (Kind::PutAuthority, Phase::Ahead) => {
                upload.serial = header.allocation;
                upload.phase = Phase::Prepared;
                upload.lead = false;
                upload.handed = true;
            }
            // Before PUT READY, PUT AUTHORITY confirms that the owner still holds the PUT, so the count of unanswered sends restarts.
            (Kind::PutAuthority, Phase::Prepared) if header.allocation == upload.serial => {
                upload.sends = 0;
            }
            // The READY, ACK and RESULT arms below require the shape fixed by PREPARE. Canonical frames bound their receipt index and grant by their fragment count, so matching shapes bound both by the prepared count.
            (Kind::PutReady, Phase::Ready | Phase::Received) if upload.fits(header) => {
                upload.sends = 0;
                upload.grant = upload.grant.max(header.grant);
            }
            (Kind::PutReady, Phase::Prepared | Phase::Ahead) if upload.fits(header) => {
                if upload.phase == Phase::Ahead {
                    upload.serial = header.allocation;
                    upload.lead = false;
                    upload.handed = true;
                }
                upload.phase = Phase::Ready;
                upload.cut = FRAGMENT_LEN - header.offset as u32;
                upload.sends = 0;
                upload.grant = header.grant;
                upload.due = upload.cancelled;
                upload.retry_us = now_us.saturating_add(retry_us);
                upload.receipt(header.index, now_us, retry_us);
                if upload.ahead != 0 && header.flags & PUT_AHEAD == 0 {
                    let mut at = upload.first;
                    while let Some(here) = at {
                        let held = &mut self.slots[here as usize];
                        held.due |= held.index() >= upload.base;
                        at = held.next;
                    }
                    upload.cursor = first_due(&self.slots, upload.first);
                }
            }
            (Kind::PutAck, Phase::Ready | Phase::Received) if upload.fits(header) => {
                // A conforming owner receipts only fragments it received, so a receipt above the fragments that count as sent is dropped ahead of every write.
                if header.index > upload.sent_prefix {
                    return false;
                }
                upload.sends = 0;
                if header.index > upload.base {
                    upload.retry_us = now_us.saturating_add(retry_us);
                }
                upload.grant = upload.grant.max(header.grant);
                upload.due &= upload.cancelled;
                let mask_at_base = header.index >= upload.base;
                upload.receipt(header.index, now_us, retry_us);
                // Mask bit `i` names fragment `base + 1 + i`; the base itself is always a hole.
                let (base, mask) = (upload.base, header.offset);
                let named = if mask_at_base {
                    64 - mask.leading_zeros()
                } else {
                    0
                };
                if mask_at_base {
                    upload.gap_us = u64::MAX;
                }
                if named > 0 {
                    let mut at = upload.first;
                    while let Some(here) = at {
                        let slot = &mut self.slots[here as usize];
                        let index = slot.index();
                        at = slot.next;
                        if index < base {
                            continue;
                        }
                        let rel = index - base;
                        if rel > named {
                            break;
                        }
                        if rel > 0 && mask & 1 << (rel - 1) != 0 {
                            slot.end_gap();
                            continue;
                        }
                        let later = mask.checked_shr(rel + FLOWS - 1).unwrap_or(0);
                        let lost = later & OWN_FLOW != 0;
                        if !lost && !slot.gap && now_us >= slot.guard_us {
                            slot.gap = true;
                            slot.guard_us = now_us.saturating_add(GAP_WAIT_US);
                        }
                        if now_us >= slot.guard_us || (lost && slot.gap) {
                            slot.repeat(now_us, retry_us);
                            if upload
                                .cursor
                                .is_none_or(|cursor| self.slots[cursor as usize].index() > index)
                            {
                                upload.cursor = Some(here);
                            }
                        } else if slot.gap {
                            upload.gap_us = upload.gap_us.min(slot.guard_us);
                        }
                    }
                }
            }
            (Kind::PutResult, Phase::Ahead | Phase::Prepared | Phase::Ready | Phase::Received)
                if upload.fits(header) =>
            {
                // In `Ahead` or `Prepared`, a `PutResult` can complete an upload only if the upload has no fragments or `sent_prefix` covers them all.
                let unsent = upload.shape.is_some_and(|shape| {
                    shape.total() != 0 && upload.sent_prefix < shape.count(upload.cut)
                });
                if matches!(upload.phase, Phase::Ahead | Phase::Prepared) && unsent {
                    return false;
                }
                upload.decide(UploadOutcome::Published);
                follows = settled;
                #[cfg(test)]
                {
                    self.results += 1;
                }
            }
            (Kind::PutError, phase) => match Status::from_wire(header.status) {
                Some(Status::UnknownOutcome) => {
                    upload.decide(UploadOutcome::Unknown);
                    follows = settled;
                }
                Some(_)
                    if !matches!(phase, Phase::Begin | Phase::Ahead) && header.allocation == 0 =>
                {
                    return false;
                }
                Some(status) => {
                    upload.decide(UploadOutcome::Failed(status));
                    follows = settled || status == Status::RequestPressure;
                }
                None => return false,
            },
            _ => return false,
        }
        debug_assert!(
            !matches!(header.kind, Kind::PutReady | Kind::PutAck | Kind::PutResult)
                || upload.fits(header),
            "READY, ACK and RESULT act only on the prepared shape"
        );
        self.timers.set(usize::from(id.slot()), upload.timer());
        // A reply that crosses a sent PUT CANCEL makes the CANCEL due again.
        if upload.due {
            self.marked.set(id.slot());
        }
        if upload.first.is_some() {
            self.pending |=
                PARKED * u8::from(Self::release(&mut self.slots, &mut self.free, upload));
        }
        self.mark_data(id.slot(), upload);
        if upload.seen() != seen {
            self.touch(id.slot());
        }
        if follows {
            Self::follow(requests, session, header);
        }
        true
    }

    #[cold]
    fn ended(requests: &mut ClientRequests<'_>, session: Admitted, header: &Header) {
        match header.kind {
            Kind::PutResult | Kind::PutError => requests.settle(session, header),
            Kind::PutAuthority | Kind::PutReady | Kind::PutAck => {
                requests.answer_upload(session, header);
            }
            _ => {}
        }
    }

    #[cold]
    fn follow(requests: &mut ClientRequests<'_>, session: Admitted, header: &Header) {
        if header.kind == Kind::PutError && header.status == Status::RequestPressure as u16 {
            requests.mark_refused(session.peer, header.request);
            requests.refused(session.peer);
        }
        requests.settle(session, header);
    }

    /// Decides each upload whose deadline or retries ran out, makes due each one whose retry timer fired, and frees the source slots each upload no longer needs.
    #[inline]
    pub fn tick(&mut self, requests: &mut ClientRequests<'_>, now_us: u64, accepted: &u32) {
        self.check_pair(requests);
        if self.timers.floor().is_none_or(|floor| now_us < floor) && self.pending == 0 {
            debug_assert!(
                self.uploads(requests)
                    .all(|upload| upload.timer().is_none_or(|at| at > now_us)
                        && upload.first.is_none_or(|at| {
                            !upload.releases_all() && self.slots[at as usize].index() >= upload.base
                        }))
                    && self.live.iter().all(|&slot| {
                        requests
                            .table()
                            .live_id(u32::from(slot))
                            .and_then(|id| requests.upload(id))
                            .is_none_or(|upload| {
                                self.timers.get(usize::from(slot)) == upload.timer()
                            })
                    }),
                "below the floor no timer is due, and with nothing parked no upload holds a slot it no longer needs"
            );
            return;
        }
        self.scan(requests, now_us, accepted);
    }

    /// Acts on every upload whose timer is due, retries parked releases, and refolds the floor.
    fn scan(&mut self, requests: &mut ClientRequests<'_>, now_us: u64, accepted: &u32) {
        let (retry_us, attempts) = (self.config.retry_us, self.config.attempts);
        let end = requests.table().high_water() as usize;
        let mut from = 0;
        while let Some(slot) = self.timers.next_due(from, end, now_us) {
            from = slot + 1;
            let Some((_, upload)) = requests
                .live_upload_mut(slot as u32)
                .filter(|(_, upload)| upload.undecided())
            else {
                self.timers.set(slot, None);
                continue;
            };
            let mut left = None;
            if now_us >= upload.deadline_us {
                upload.decide(upload.uncertain());
            } else if upload.waits() && !upload.due && now_us >= upload.retry_us {
                // `sends` counts the first send too, so the upload ends once it exceeds the resend budget.
                if upload.sends > u64::from(attempts) {
                    upload.decide(upload.uncertain());
                    left = upload.handed.then(|| upload.left());
                } else {
                    upload.due = true;
                    upload.retry_us = now_us.saturating_add(retry_us);
                    upload.gap_us = u64::MAX;
                    self.marked.set(slot as u16);
                    // A retry in `Ready` resends every held fragment the receipt has not passed, with the PREPARE it queued.
                    upload.lead = upload.phase == Phase::Ahead;
                    if (upload.phase == Phase::Ready || upload.lead) && upload.takes_data() {
                        let mut at = upload.first;
                        while let Some(here) = at {
                            let held = &mut self.slots[here as usize];
                            if held.index() >= upload.base {
                                held.due = true;
                                held.end_gap();
                            }
                            at = held.next;
                        }
                        upload.cursor = first_due(&self.slots, upload.first);
                        self.mark_data(slot as u16, upload);
                    }
                }
            } else if now_us >= upload.gap_us {
                // The receipt named the other fragments, so the holes alone go again.
                upload.gap_us = u64::MAX;
                let mut at = upload.first;
                while let Some(here) = at {
                    let held = &mut self.slots[here as usize];
                    at = held.next;
                    if !held.gap || held.index() < upload.base {
                        continue;
                    }
                    if now_us >= held.guard_us {
                        held.repeat(now_us, retry_us);
                    } else {
                        upload.gap_us = upload.gap_us.min(held.guard_us);
                    }
                }
                upload.cursor = first_due(&self.slots, upload.first);
                self.mark_data(slot as u16, upload);
            }
            if !upload.undecided() {
                self.touch(slot as u16);
                self.pending |=
                    PARKED * u8::from(Self::release(&mut self.slots, &mut self.free, upload));
            }
            self.timers.set(slot, upload.timer());
            if let Some(left) = left {
                requests.leave(left);
                self.pending |= ARMED;
            }
        }
        if self.pending & PARKED != 0 {
            self.reclaim(requests);
        }
        if self.pending & ARMED != 0 && *accepted != 0 {
            self.pending &= !ARMED;
            requests.heard();
        }
        self.timers.fold(end);
    }

    pub(super) fn close_all(&mut self, requests: &mut ClientRequests<'_>) {
        self.check_pair(requests);
        for at in 0..self.live.len() {
            let slot = self.live[at];
            if let Some((_, upload)) = requests.live_upload_mut(u32::from(slot)) {
                self.end(slot, upload);
            }
        }
    }

    /// Decides `upload`, in table slot `slot`, as its possible send makes it, `Unknown` or `NotStarted`, and frees the slots it held.
    fn end(&mut self, slot: u16, upload: &mut Upload) {
        upload.decide(upload.uncertain());
        self.touch(slot);
        self.timers.set(usize::from(slot), upload.timer());
        self.pending |= PARKED * u8::from(Self::release(&mut self.slots, &mut self.free, upload));
    }

    pub fn end_session(&mut self, requests: &mut ClientRequests<'_>, epoch: u64) {
        self.check_pair(requests);
        self.pending &= !ARMED;
        for at in 0..self.live.len() {
            let slot = self.live[at];
            if let Some((_, upload)) = requests
                .live_upload_mut(u32::from(slot))
                .filter(|(_, upload)| upload.epoch == epoch)
            {
                self.end(slot, upload);
            }
        }
    }

    /// Whether some upload may have a control frame or a fragment due, so a send batch keeps one send for [`poll`](Self::poll) and [`data`](Self::data).
    #[inline]
    pub(super) fn may_send(&self) -> bool {
        self.marked.maybe_any(&self.data)
    }

    #[inline]
    pub(super) fn poll(
        &mut self,
        requests: &mut ClientRequests<'_>,
        now_us: u64,
        budget: usize,
        send: impl FnMut(u64, Header) -> bool,
    ) -> usize {
        self.check_pair(requests);
        debug_assert!(
            self.live.iter().all(|&slot| {
                self.marked.contains(slot)
                    || requests
                        .table()
                        .live_id(u32::from(slot))
                        .and_then(|id| requests.upload(id))
                        .is_none_or(|upload| !upload.due)
            }),
            "every upload with a frame due is marked"
        );
        self.send_marked(requests, now_us, budget, send)
    }

    fn send_marked(
        &mut self,
        requests: &mut ClientRequests<'_>,
        now_us: u64,
        budget: usize,
        mut send: impl FnMut(u64, Header) -> bool,
    ) -> usize {
        let slots = requests.table().slots();
        let (mut staged, mut visited, mut from) = (0, 0, self.cursor);
        // Visits marked slots in slot order from the cursor, wrapping, until every slot is passed once; the cursor stays on the first due slot the budget left unsent.
        while visited < slots {
            let Some(at) = self.marked.next(from) else {
                break;
            };
            visited += if at >= from {
                at - from + 1
            } else {
                at + slots - from + 1
            };
            if visited > slots {
                break;
            }
            let slot = at as u16;
            let next = if at + 1 < slots { at + 1 } else { 0 };
            let Some((_, upload)) = requests
                .live_upload_mut(at)
                .filter(|(_, upload)| upload.due)
            else {
                self.marked.remove(slot);
                from = next;
                self.cursor = from;
                continue;
            };
            if staged == budget {
                self.cursor = at;
                break;
            }
            from = next;
            self.cursor = from;
            self.marked.remove(slot);
            upload.staged = Staged::Frames {
                lead: upload.lead,
                retry_us: upload.retry_us,
            };
            let mut taken = send(upload.epoch, upload.frame(now_us));
            // A BEGIN that leads is followed by its PREPARE. A cancelled upload's one frame is its PUT CANCEL, whatever its lead reads.
            if taken && !upload.cancelled && std::mem::take(&mut upload.lead) {
                staged += 1;
                if staged == budget {
                    // The poll's budget ended behind the BEGIN: the PREPARE is left to the next poll, and the staging counts no send. The retry time is the one that a BEGIN which its call loses waits to, with its PREPARE; the PREPARE's own staging sets it anew.
                    upload.retry_us = now_us.saturating_add(self.config.retry_us);
                    self.marked.set(slot);
                    self.cursor = at;
                    break;
                }
                taken = send(upload.epoch, upload.frame(now_us));
            }
            if !taken {
                self.end(slot, upload);
                continue;
            }
            upload.due = false;
            upload.sends += 1;
            upload.retry_us = now_us.saturating_add(self.config.retry_us);
            self.timers.set(usize::from(slot), upload.timer());
            staged += 1;
        }
        staged
    }

    /// The send batch's report of one control frame that it staged for the upload of `wire`: whether a send call carried the frame (`reached`) and whether the transport took it (`taken`). A frame that a call carried hands the upload, whatever the transport did with it, since that call may have shown the frame to the owner, and no report takes that back.
    ///
    /// A frame that the transport did not take leaves its upload as it stood ahead of the staging: due, with its retry time and its count of sends, of which the staging's one send goes back, once for the staging, and only where the staging counted one. So a BEGIN and its PREPARE that no call took give back one send between them, and a BEGIN that the poll's budget cut from its PREPARE, whose staging counted none, gives back none. The lead goes back as it stood, and an upload that sends its PREPARE ahead of the owner's answer is led by its BEGIN again whichever of its frames was not taken, a PREPARE that went alone among them. Two cases stand apart, both of a PREPARE behind a BEGIN that a call took or lost:
    ///
    /// - a call carried the PREPARE and took nothing: both frames are due again, the BEGIN ahead of the PREPARE, and the staging's one send goes back;
    /// - no call carried the PREPARE: the call that carried its BEGIN was refused as recovery due, which lost the BEGIN and ended the pass. The pair's one send stands, and the two wait for the upload's retry. A PREPARE never goes alone behind a BEGIN that its call lost: an owner that no BEGIN reached drops a PREPARE that was sent ahead, so the frame would spend one of the upload's sends and reach nothing.
    pub(super) fn handed(
        &mut self,
        requests: &mut ClientRequests<'_>,
        wire: (PeerId, u64),
        reached: bool,
        taken: bool,
    ) {
        self.reported(requests, wire, reached, taken, false);
    }

    /// The send batch's report of a staged control frame that a send call carried and lost: the transport failed the call that the frame led, or refused the call as recovery due. The frame hands the upload, as one that the transport took does, and is offered no second time ahead of the upload's retry. One staging reads it otherwise: a BEGIN that the poll's budget cut from its PREPARE. Where the transport took that BEGIN the next poll stages the PREPARE alone; where its call lost it, the two wait for the upload's retry as a pair, and the lost BEGIN counts as the staging's one send.
    pub(super) fn lost(&mut self, requests: &mut ClientRequests<'_>, wire: (PeerId, u64)) {
        self.reported(requests, wire, true, true, true);
    }

    /// [`handed`](Self::handed), and [`lost`](Self::lost) where `lost` is set beside `reached` and `taken`.
    fn reported(
        &mut self,
        requests: &mut ClientRequests<'_>,
        (peer, wire): (PeerId, u64),
        reached: bool,
        taken: bool,
        lost: bool,
    ) {
        self.check_pair(requests);
        let Some((id, upload)) = requests.route_upload_mut(peer, wire) else {
            return;
        };
        let slot = id.slot();
        let first = reached && !upload.handed;
        upload.handed |= reached;
        // The lead and the retry time that go back with the frame, where it goes back.
        let mut back = None;
        match std::mem::take(&mut upload.staged) {
            Staged::Frames { lead, retry_us } if !taken => back = Some((lead, retry_us)),
            // A BEGIN that leads: a staging that left the upload due cut it from its PREPARE, and any other staged the PREPARE behind it.
            Staged::Frames {
                lead: true,
                retry_us,
            } if !upload.cancelled && upload.undecided() => {
                if !upload.due {
                    upload.staged = Staged::Prepare { retry_us };
                } else if lost {
                    upload.due = false;
                    upload.sends += 1;
                    self.timers.set(usize::from(slot), upload.timer());
                }
            }
            Staged::Prepare { retry_us } if !taken && reached => back = Some((true, retry_us)),
            Staged::Reported | Staged::Frames { .. } | Staged::Prepare { .. } => {}
        }
        if let Some((lead, retry_us)) = back
            && upload.undecided()
        {
            // An upload that is due behind its staging counted no send for it.
            if !upload.due {
                upload.sends = upload.sends.saturating_sub(1);
            }
            upload.due = true;
            // The lead goes back as it stood, and an upload that sends its PREPARE ahead is led by its BEGIN again, also where the frame that no call took was a PREPARE that went alone: a second BEGIN costs a datagram, and a PREPARE sent ahead that reaches an owner with no BEGIN is dropped there, which leaves the upload to its retry.
            upload.lead = lead || (upload.phase == Phase::Ahead && !upload.cancelled);
            upload.retry_us = retry_us;
            self.timers.set(usize::from(slot), upload.timer());
            self.marked.set(slot);
        }
        if first {
            requests.succeed(peer, wire);
        }
    }

    /// Whether a frame is due and the least upload timer; raises of the timer at the floor since the last read cost at most one fold of their stale paths here.
    #[inline]
    pub(super) fn wake(&self, requests: &ClientRequests<'_>) -> (bool, Option<u64>) {
        self.check_pair(requests);
        let least = self.timers.least(requests.table().high_water() as usize);
        debug_assert_eq!(
            least,
            self.uploads(requests).filter_map(Upload::timer).min(),
            "an exact floor is the least upload timer"
        );
        let upload = |slot: u32| {
            requests
                .table()
                .live_id(slot)
                .and_then(|id| requests.upload(id))
        };
        let due = self
            .marked
            .any(|slot| upload(slot).is_some_and(|upload| upload.due))
            || self.data.any(|slot| {
                upload(slot).is_some_and(|upload| {
                    upload.takes_data()
                        && self
                            .due_from(upload)
                            .is_some_and(|index| index < upload.grant)
                })
            });
        (due, least)
    }
}

/// The first due slot on a chain from `from`, following each slot's `next`.
fn first_due(slots: &[SourceSlot<'_>], from: Option<u32>) -> Option<u32> {
    let mut at = from;
    while let Some(here) = at {
        if slots[here as usize].due {
            return Some(here);
        }
        at = slots[here as usize].next;
    }
    None
}
