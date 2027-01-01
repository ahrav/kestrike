//! The canonical frame: a 192-byte big-endian header, the body behind it, and the checks that accept exactly the canonical encodings. The body starts at offset 192 on every kind but PUT DATA.
//!
//! Header layout, big-endian at fixed offsets: magic `IMGNET01` at 0; version `u16` at 8, holding 5; kind `u8` at 10; flags `u8` at 11; header length `u16` at 12, holding 192, and READY's `cut_ahead` `u16` at 14; principal `u32` at 16 and key epoch `u32` at 20; owner boot nonce at 24 and client boot nonce at 40, 16 bytes each; request ID at 56, packet sequence at 64, verified allocation ID, PUT fill serial or INVALIDATE interval low end at 72 and total logical bytes at 80, `u64` each; metadata length `u32` at 88 and body length `u32` at 92; fragment index or ACK base `u32` at 96 and fragment count `u32` at 100; logical stream offset, PUT BEGIN's cache version, INVALIDATE interval high end or an ACK's receipt mask, `u64` at 104; datagram body length `u32` at 112 and receive-slot grant `u32` at 116; status `u16` at 120 and READY's `put_ahead` `u16` at 122; GET's wait, PUT BEGIN's authority duration or PUT PREPARE's time to live, in milliseconds, `u32` at 124; the full key at 128 (32 bytes); header crc32c `u32` at 160 and body crc32c `u32` at 164; peer session epoch `u64` at 168; truncated HMAC tag at 176 (16 bytes).
//!
//! Invariants owned by this module:
//!
//! - [`parse`] reads only the received bytes, at fixed offsets, with no alignment or layout assumption, and allocates nothing. It checks, in order: the receive's truncation flag and the 192-byte minimum; magic and header length; version, kind, flags and reserved fields; the datagram body length against the bytes received from the body's offset on; every field constraint of the kind, with arithmetic widened to `u64` so no sum or product overflows; then the header crc, which is the crc32c over `[0, 176)` with the bytes `[160, 164)` read as four zero bytes. It returns the first failure. The field constraints of every kind begin with the client boot nonce, the owner boot nonce, the peer session epoch and the status, in that order. The order of the remaining constraints differs by kind, and a bootstrap or ownership kind checks its body last. A header that passes every check also passes on a branch-light path that tests the same constraints in one combined pass, and that path accepts only headers the ordered checks accept.
//! - A parsed [`Frame`] leaves the body crc to [`Frame::check_body`], and callers check it only after the frame's tag verifies under [`KeyRing::authenticate`](super::KeyRing::authenticate), so they trust no unauthenticated body byte.
//! - [`encode`] writes the header for at most two borrowed payload slices, folding the body crc over the slices and the header crc over the header, without concatenating payload; it refuses a header that [`parse`] would refuse, so every encoded frame is canonical.
//! - For DATA's or PUT DATA's kind byte with a covered body of one 16-byte slice, the 180-byte MAC input consists of the domain block, header bytes `[0, 112)`, the key `[128, 160)`, the covered body and the body crc `[164, 168)`. The covered body is the 16-byte digest of the frame's body (see [`KeyRing::mac_input`](super::KeyRing::mac_input)). The domain block holds the owner endpoint identifier, the direction, the peer session epoch from header bytes `[168, 176)` and three zero bytes.
//! - For any other kind byte with an empty covered body, the 180-byte MAC input consists of the domain block, header bytes `[0, 160)` and the body crc `[164, 168)`. Tag computation uses this layout for listed and unlisted kind bytes, including header bytes that [`parse`] has not checked. [`parse`] requires empty bodies for GET, ACK, ERROR, CANCEL, PUT BEGIN, PUT AUTHORITY, PUT PREPARE, PUT READY, PUT ACK, PUT RESULT, PUT ERROR, PUT CANCEL, INVALIDATE, INVALIDATED and PARKED.
//! - For every other input, the MAC input consists of the domain block, header bytes `[0, 176)` and the covered body, and is at least 192 bytes long. HELLO, CHALLENGE, CONFIRM, READY and the six ownership kinds use this layout. Their covered body is the whole declared body, which [`parse`] requires to be nonempty.
//! - The kind byte is at MAC input offset 26. MAC inputs of different layouts differ in length or in the kind byte.
//! - A PUT DATA datagram carries a 16-byte header tag at `[192, 208)`, then a pad, then its body. Let `d` be the high 16 bits of its offset field. The pad is `d` bytes long if the field's low 48 bits are zero, the count is at least 2 and `d` is below 8192; otherwise it is empty. The first fragment of an upload of several therefore ends where a whole one would. The client fills the pad with zeros. The crcs, the tags and the checks all leave the pad's bytes out.
//! - A 180-byte MAC input leaves the header crc out, and [`parse`] accepts only the value that its crc rule above gives. For the 180-byte layout of DATA and PUT DATA, [`parse`] also fixes the values in `[112, 128)`: the datagram body length equals the length the fragment rule gives the frame's index under its total and offset field, and the remaining twelve bytes are zero. Two accepted frames that differ in a header byte before the tag therefore have different MAC inputs.
//! - Zero is reserved: the client boot nonce is nonzero on every frame, and the owner boot nonce and the peer session epoch are zero exactly on HELLO, which precedes both, so every session epoch an endpoint issues is at least 1.
//! - The version field holds [`VERSION`]: a frame with any other value, version 2 included, fails with `FrameError::Version` after the magic and header-length checks. [`Kind`] and [`Status`] are closed sets: an unlisted value rejects the frame. The nine bootstrap and GET kinds are 1 to 5, 7, 8, 10 and 11, the nine PUT kinds 12 to 20, the six ownership kinds 21 to 26, INVALIDATE and INVALIDATED 27 and 28, and PARKED 29. The 23 GET statuses are 1 to 23 and the seven PUT statuses 24 to 30.
//! - A field that a kind carries takes every value within that kind's rules, and every remaining field of the kind is zero. Every kind carries the principal, the key epoch and the packet sequence. The ownership kinds also carry a request, and the GET and PUT kinds, INVALIDATE, INVALIDATED and PARKED a request and a key.
//! - HELLO, CHALLENGE and CONFIRM carry the 8-byte control body, and READY carries `cut_ahead`, `put_ahead` and the body [`ReadyBody`](super::ownership::ReadyBody) decodes. Each ownership kind's body is the envelope [`OwnershipBody`](super::ownership::OwnershipBody) decodes.
//! - INVALIDATE and INVALIDATED carry the inclusive version interval, its low end in the allocation field and its high end in the offset field; an interval whose low end exceeds its high end fails at the offset field. INVALIDATED echoes the INVALIDATE it acknowledges.
//! - PARKED, kind 29, is a frame of version [`VERSION`]. [`parse`] returns `FrameError::Version` for a frame of another version before it checks the kind.
//! - A wire slot's operation is decidable from the kind alone: PUT has its own error and cancel kinds.
//! - GET fields: GET carries the wait, an initial grant from 1 to [`MAX_WINDOW`] and the client's metadata and body limits. DATA and ACK carry the object's manifest: the allocation, both lengths, their sum as the total, and the fragment count. Each fragment ahead of the last holds 8192 bytes, and the last holds the remaining 1 to 8192 bytes. DATA carries one fragment, with an index below the count and an offset of 8192 times the index. A zero-byte object has count zero and one DATA frame, with index, offset and datagram body length zero. ACK carries the cumulative receipt base, at most the count, the receipt mask and the cumulative grant. ERROR and CANCEL carry a status.
//! - PUT fields: PUT BEGIN carries the authority duration. Its offset field carries the FILL's cache version, the per-key version of its source read; the owner's coverage check judges version 0 by the frame's key. PUT AUTHORITY, PUT READY, PUT ACK and PUT RESULT name the fill attempt by its nonzero serial in the allocation field. So do PUT PREPARE and PUT DATA, apart from a frame whose flags byte holds [`PUT_AHEAD`], which has a zero allocation field. PUT ERROR and PUT CANCEL carry zero or a serial there. PUT PREPARE, PUT READY, PUT DATA and PUT ACK carry both lengths, their sum as the total, and the fragment count of a cut. A cut has a deficit from 0 to 8191. Its first fragment has a capacity of 8192 bytes less the deficit, and every later one a capacity of 8192. All but the last are full, the last holds the remaining 1 or more bytes, and a zero-byte upload has count zero. PUT READY carries the deficit in the offset field and the initial cumulative grant, at most the count and at most [`MAX_WINDOW`]. PUT PREPARE carries the time to live, and a deficit and a grant as PUT READY does. That grant is a limit: the client may send the fragments below it ahead of PUT READY, and may send fewer. A zero grant requires a zero offset field. PUT DATA carries one fragment of the cut, with an index below the count; its offset field holds the fragment's payload offset in its low 48 bits and the deficit in its high 16. PUT ACK carries a count that some deficit gives, the cumulative receipt base, at most the count, a receipt mask naming only fragments below the grant, and the cumulative grant, from the base to the count and at most [`MAX_WINDOW`] above the base. An upload's current grant never decreases, so every fragment the owner holds stays below it; a repeated PUT READY still carries the initial grant. PUT RESULT carries the manifest of the published object, with the serial as its allocation.
//! - The owner keeps a PUT's retained outcome only for its configured linger after the request's deadline or end, as it keeps a GET's cached terminal; no field carries that horizon, so a PUT RESULT's `remaining_ms` is zero. A deployment keeps the linger at least the longest gap between a client's retries, so a retry inside the client's deadline finds the outcome.
//! - An ACK's offset field is its receipt mask: bit `i` set means the ACK's sender holds fragment `base + 1 + i`, so every set bit names a fragment below the count, or below the grant for PUT ACK, and an ACK whose base is that bound or one below it carries a zero mask.

use crate::storage::Crc32c;

use super::datagram::{HEADER_LEN, HEADER_TAG_LEN, MAX_PAYLOAD_SLICES};
use super::geometry::{FRAGMENT_LEN, FragmentGeometry};

/// `IMGNET01`: the first eight bytes of every frame.
pub const MAGIC: [u8; 8] = *b"IMGNET01";

/// The wire version every frame carries.
pub const VERSION: u16 = 5;

/// Header bytes the header crc and the MAC cover: everything before the tag.
pub const AUTHENTICATED_LEN: usize = 176;

/// The body of HELLO, CHALLENGE and CONFIRM, and the first bytes of a READY body: the request-slot cap, from 1 to [`MAX_SLOT_CAP`], and the window cap, from 1 to [`MAX_WINDOW`].
pub const BOOTSTRAP_BODY_LEN: usize = 8;

/// The largest negotiable receive window, in fragments.
pub const MAX_WINDOW: u32 = 4096;

/// Doublings of a request's retry wait on either end after consecutive retries without progress. A congested path that drops a window's fragments loses its retransmissions too, so each unanswered retry spaces the next one further, and progress restores the configured wait. Both ends double alike: a client and an owner with equal `retry_us` and `attempts` run the same schedule of waits, so the owner's backed-off silence stays within the client's total retry time. A client also restarts its clock on any DATA and pauses it while every granted fragment awaits release, so the two schedules match within those restarts.
pub const RETRY_DOUBLINGS: u32 = 3;

pub(super) fn retry_wait(retry_us: u64, attempts: u32) -> u64 {
    retry_us.saturating_mul(1 << attempts.min(RETRY_DOUBLINGS))
}

/// The largest negotiable request-slot cap.
pub const MAX_SLOT_CAP: u32 = 1 << 16;

const VERSION_AT: usize = 8;
pub(crate) const KIND_AT: usize = 10;
pub(crate) const FLAGS_AT: usize = 11;
const HEADER_LEN_AT: usize = 12;
const RESERVED_AT: usize = 14;
const PRINCIPAL_AT: usize = 16;
const KEY_EPOCH_AT: usize = 20;
const OWNER_NONCE_AT: usize = 24;
const CLIENT_NONCE_AT: usize = 40;
pub(crate) const REQUEST_AT: usize = 56;
const SEQUENCE_AT: usize = 64;
const ALLOCATION_AT: usize = 72;
const TOTAL_AT: usize = 80;
const METADATA_AT: usize = 88;
const BODY_AT: usize = 92;
pub(crate) const INDEX_AT: usize = 96;
const COUNT_AT: usize = 100;
const OFFSET_AT: usize = 104;
pub(super) const DATAGRAM_AT: usize = 112;
const GRANT_AT: usize = 116;
const STATUS_AT: usize = 120;
const STATUS_RESERVED_AT: usize = 122;
const REMAINING_AT: usize = 124;
pub(super) const KEY_AT: usize = 128;
const HEADER_CRC_AT: usize = 160;
pub(super) const BODY_CRC_AT: usize = 164;
const EPOCH_AT: usize = 168;
const TAG_AT: usize = 176;

/// What a frame does; a kind byte outside this set rejects the frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Kind {
    Hello = 1,
    Challenge = 2,
    Confirm = 3,
    Ready = 4,
    Get = 5,
    Data = 7,
    Ack = 8,
    Error = 10,
    Cancel = 11,
    /// Client to owner: asks for fill authority over the key before the client acquires any source byte.
    PutBegin = 12,
    /// Owner to client: the fill attempt the owner holds for the request, named by its serial.
    PutAuthority = 13,
    /// Client to owner: the object's lengths and time to live, under the serial or ahead of it.
    PutPrepare = 14,
    /// Owner to client: storage is reserved and primed; carries the first cumulative grant.
    PutReady = 15,
    /// Client to owner: one fragment of the object's metadata-then-body bytes.
    PutData = 16,
    /// Owner to client: the cumulative receipt base, receipt mask and grant.
    PutAck = 17,
    /// Owner to client: the attempt published the object.
    PutResult = 18,
    /// Owner to client: the PUT ended, or its BEGIN was refused, with a status.
    PutError = 19,
    /// Client to owner: the client ends the PUT.
    PutCancel = 20,
    /// Client to owner: which tenure holds a shard.
    WhoHolds = 21,
    /// Owner to client: the responder's view of a shard's tenure.
    Holder = 22,
    /// Owner to client: the request reached a host that is not the shard's current owner.
    WrongOwner = 23,
    /// Owner to client: a liveness beat naming the sender's tenure.
    Heartbeat = 24,
    /// Client to owner: a request to check a shard's owner on the sender's behalf.
    Probe = 25,
    /// Owner to client: the outcome of a probe.
    ProbeReply = 26,
    /// Client to owner: INVALIDATE of the key's versions from the allocation field through the offset field.
    Invalidate = 27,
    /// Owner to client: the INVALIDATE of the same request, key and interval is acknowledged.
    Invalidated = 28,
    Parked = 29,
}

impl Kind {
    /// Every kind, in wire order from 1.
    #[cfg(test)]
    pub(super) const ALL: [Self; 27] = [
        Self::Hello,
        Self::Challenge,
        Self::Confirm,
        Self::Ready,
        Self::Get,
        Self::Data,
        Self::Ack,
        Self::Error,
        Self::Cancel,
        Self::PutBegin,
        Self::PutAuthority,
        Self::PutPrepare,
        Self::PutReady,
        Self::PutData,
        Self::PutAck,
        Self::PutResult,
        Self::PutError,
        Self::PutCancel,
        Self::WhoHolds,
        Self::Holder,
        Self::WrongOwner,
        Self::Heartbeat,
        Self::Probe,
        Self::ProbeReply,
        Self::Invalidate,
        Self::Invalidated,
        Self::Parked,
    ];

    pub(super) fn from_wire(byte: u8) -> Option<Self> {
        Some(match byte {
            1 => Self::Hello,
            2 => Self::Challenge,
            3 => Self::Confirm,
            4 => Self::Ready,
            5 => Self::Get,
            7 => Self::Data,
            8 => Self::Ack,
            10 => Self::Error,
            11 => Self::Cancel,
            12 => Self::PutBegin,
            13 => Self::PutAuthority,
            14 => Self::PutPrepare,
            15 => Self::PutReady,
            16 => Self::PutData,
            17 => Self::PutAck,
            18 => Self::PutResult,
            19 => Self::PutError,
            20 => Self::PutCancel,
            21 => Self::WhoHolds,
            22 => Self::Holder,
            23 => Self::WrongOwner,
            24 => Self::Heartbeat,
            25 => Self::Probe,
            26 => Self::ProbeReply,
            27 => Self::Invalidate,
            28 => Self::Invalidated,
            29 => Self::Parked,
            _ => return None,
        })
    }

    /// HELLO, CHALLENGE, CONFIRM and READY. Each carries the 8-byte control body, except READY, whose longer body starts with it.
    pub fn is_bootstrap(self) -> bool {
        matches!(
            self,
            Self::Hello | Self::Challenge | Self::Confirm | Self::Ready
        )
    }

    /// The nine PUT kinds, numbered 12 to 20.
    pub fn is_put(self) -> bool {
        (Self::PutBegin as u8..=Self::PutCancel as u8).contains(&(self as u8))
    }

    /// The six ownership kinds, numbered 21 to 26.
    #[inline]
    pub fn is_ownership(self) -> bool {
        (Self::WhoHolds as u8..=Self::ProbeReply as u8).contains(&(self as u8))
    }

    /// The one way a frame of this kind travels.
    pub fn direction(self) -> Direction {
        match self {
            Self::WhoHolds
            | Self::Probe
            | Self::Hello
            | Self::Confirm
            | Self::Get
            | Self::Ack
            | Self::Cancel
            | Self::PutBegin
            | Self::PutPrepare
            | Self::PutData
            | Self::PutCancel
            | Self::Invalidate => Direction::ClientToOwner,
            Self::Holder
            | Self::WrongOwner
            | Self::Heartbeat
            | Self::ProbeReply
            | Self::Challenge
            | Self::Ready
            | Self::Data
            | Self::Error
            | Self::PutAuthority
            | Self::PutReady
            | Self::PutAck
            | Self::PutResult
            | Self::PutError
            | Self::Invalidated
            | Self::Parked => Direction::OwnerToClient,
        }
    }
}

/// An ERROR carries a GET status ([`is_get`](Self::is_get)) and a PUT ERROR any listed status. A CANCEL and a PUT CANCEL carry [`Cancelled`](Self::Cancelled) or [`TimedOut`](Self::TimedOut), and every other kind carries status 0. Any other value rejects the frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u16)]
pub enum Status {
    Missing = 1,
    Expired = 2,
    Contended = 3,
    LeasePressure = 4,
    ObjectPressure = 5,
    ReceivePressure = 6,
    RequestPressure = 7,
    RetransmissionPressure = 8,
    StoragePressure = 9,
    ReadOpsPressure = 10,
    TooLarge = 11,
    ClockUnavailable = 12,
    Closed = 13,
    DeviceError = 14,
    Short = 15,
    IntegrityError = 16,
    TimedOut = 17,
    Cancelled = 18,
    OwnerUnavailable = 19,
    SessionMismatch = 20,
    /// A duplicate's fingerprint differs from the live or retained request of its wire identity.
    ConflictingRequest = 21,
    CounterExhausted = 22,
    InvalidRequest = 23,
    /// The owner holds no evidence of the request's outcome: its retained outcome expired or its session retired, so the PUT may or may not have published. The owner sends it best effort and starts no work.
    UnknownOutcome = 24,
    /// Another request holds fill authority over the key; the BEGIN acquired nothing.
    InProgress = 25,
    /// The peer holds no PUT permission; the BEGIN acquired nothing.
    PermissionDenied = 26,
    /// Spent fill serials or a saturated coverage page cause the owner to refuse the key's BEGIN.
    AttemptExhausted = 27,
    /// A resent fragment's body differs from the bytes the owner holds for its index or, after the owner consumed that fragment, from the body the original frame's tag covers; the upload ends.
    ConflictingData = 28,
    Held = 29,
    Covered = 30,
}

impl Status {
    pub fn from_wire(value: u16) -> Option<Self> {
        Some(match value {
            1 => Self::Missing,
            2 => Self::Expired,
            3 => Self::Contended,
            4 => Self::LeasePressure,
            5 => Self::ObjectPressure,
            6 => Self::ReceivePressure,
            7 => Self::RequestPressure,
            8 => Self::RetransmissionPressure,
            9 => Self::StoragePressure,
            10 => Self::ReadOpsPressure,
            11 => Self::TooLarge,
            12 => Self::ClockUnavailable,
            13 => Self::Closed,
            14 => Self::DeviceError,
            15 => Self::Short,
            16 => Self::IntegrityError,
            17 => Self::TimedOut,
            18 => Self::Cancelled,
            19 => Self::OwnerUnavailable,
            20 => Self::SessionMismatch,
            21 => Self::ConflictingRequest,
            22 => Self::CounterExhausted,
            23 => Self::InvalidRequest,
            24 => Self::UnknownOutcome,
            25 => Self::InProgress,
            26 => Self::PermissionDenied,
            27 => Self::AttemptExhausted,
            28 => Self::ConflictingData,
            29 => Self::Held,
            30 => Self::Covered,
            _ => return None,
        })
    }

    /// Statuses 1 to 23, the ones a GET's ERROR carries.
    pub fn is_get(self) -> bool {
        self as u16 <= Self::InvalidRequest as u16
    }
}

/// Which way a frame travels, the direction byte of the MAC domain block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Direction {
    ClientToOwner = 1,
    OwnerToClient = 2,
}

#[inline(always)]
pub(super) fn digest_direction(kind: u8) -> Option<Direction> {
    const DATA: u8 = Kind::Data as u8;
    const PUT_DATA: u8 = Kind::PutData as u8;
    match kind {
        DATA => Some(Direction::OwnerToClient),
        PUT_DATA => Some(Direction::ClientToOwner),
        _ => None,
    }
}

/// [`parse`] checks the fixed fields, the kind-specific constraints and the header crc.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub kind: Kind,
    pub principal: u32,
    pub key_epoch: u32,
    pub owner_nonce: [u8; 16],
    pub client_nonce: [u8; 16],
    pub request: u64,
    pub sequence: u64,
    /// The verified allocation ID that DATA and ACK name, a PUT's fill serial, or an INVALIDATE's or INVALIDATED's interval low end. [`parse`] takes every value on DATA and ACK. The first DATA a client takes binds the request's allocation, and the client drops DATA that names another. While a GET is live, its owner drops an ACK whose allocation differs from that of the object it sends. Once the GET has ended in an ERROR, an ACK of its session, request and key draws that ERROR for as long as the owner keeps it, whatever allocation and grant the ACK carries.
    pub allocation: u64,
    pub total: u64,
    /// On a GET, `metadata_len` and `body_len` are the client's limits in bytes, and each may be zero. The owner answers [`Status::TooLarge`] when either length of the object exceeds its limit.
    pub metadata_len: u32,
    pub body_len: u32,
    /// The fragment index, or an ACK's cumulative receipt base.
    pub index: u32,
    pub count: u32,
    /// For DATA, `offset` stores the fragment's payload offset. For PUT DATA, its low 48 bits store the payload offset, and its high 16 bits store the cut's deficit. PUT PREPARE and PUT READY store that deficit alone. PUT BEGIN stores the cache version. INVALIDATE and INVALIDATED store the interval's high end. ACK stores a receipt mask: a set bit `i` means the ACK's sender holds fragment `index + 1 + i`.
    pub offset: u64,
    /// Bytes of the datagram's body.
    pub datagram_len: u32,
    /// GET grants its initial receive slots, and a PUT PREPARE's grant limits the fragments that the client may send ahead of PUT READY. An ACK, a PUT READY and a PUT ACK carry a cumulative grant: the sender of the data, a GET's owner or a PUT's client, may send the fragments with indices below it. [`parse`] takes every value on an ACK. While a GET is live, its owner starts from the GET's grant and drops an ACK whose grant is below the last one it took, or above the ACK's base plus the session's window.
    pub grant: u32,
    pub status: u16,
    /// GET's wait, PUT BEGIN's authority duration or PUT PREPARE's time to live, each in milliseconds and nonzero.
    pub remaining_ms: u32,
    pub key: [u8; 32],
    pub epoch: u64,
    pub tag: [u8; 16],
    pub flags: u8,
    pub put_ahead: u16,
    pub cut_ahead: u16,
}

/// The one flag that [`parse`] takes, on PUT PREPARE, PUT DATA and PUT READY. On a PUT PREPARE or PUT DATA it goes with a zero allocation field and says nothing of what the client knows: DATA sent ahead of PUT READY may carry it after PUT AUTHORITY has named the serial. On a PUT READY, a set flag tells the client to hold back the fragments that it sent ahead: this READY alone is no reason to send them again. It is no receipt: the PUT ACK states what arrived. A clear flag tells the client to send those fragments again under the serial, as far as the grant goes.
pub const PUT_AHEAD: u8 = 0x01;

/// A frame constraint a kind places on a header field or on its body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    /// A READY or ownership body broke the grammar, for the reason it carries.
    Body(super::ownership::OwnershipError),
    OwnerNonce,
    ClientNonce,
    Request,
    Allocation,
    Total,
    MetadataLen,
    BodyLen,
    Index,
    Count,
    Offset,
    DatagramLen,
    Grant,
    Status,
    Remaining,
    Key,
    Epoch,
    /// A HELLO, CHALLENGE or CONFIRM body's request-slot cap; a READY body reports its caps through `Body`.
    SlotCap,
    /// A HELLO, CHALLENGE or CONFIRM body's window cap; a READY body reports its caps through `Body`.
    WindowCap,
}

/// The first check a datagram failed, in the processing order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameError {
    /// The datagram was longer than the receive box.
    Truncated,
    /// Fewer than 192 bytes arrived.
    Short {
        len: usize,
    },
    Magic,
    HeaderLen {
        found: u16,
    },
    Version {
        found: u16,
    },
    Kind {
        found: u8,
    },
    Flags {
        found: u8,
    },
    /// `cut_ahead` or `put_ahead` is nonzero on a kind other than READY.
    Reserved,
    /// The datagram body length field differs from `received`, or a PUT DATA datagram ends before its body's offset. [`parse`] sets `received` to the number of bytes from that offset on, or to zero where the datagram ends before it. [`encode`] sets it to the sum of the payload slices' lengths.
    DatagramLen {
        declared: u32,
        received: usize,
    },
    /// A field breaks its kind's canonical constraint.
    Field {
        kind: Kind,
        field: Field,
    },
    HeaderCrc {
        stored: u32,
        computed: u32,
    },
    BodyCrc {
        stored: u32,
        computed: u32,
    },
}

/// `found` records the received frame's wire version; `spoken` records [`VERSION`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OtherVersion {
    pub found: u16,
    pub spoken: u16,
}

impl std::fmt::Display for OtherVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "received a frame of wire version {}; this endpoint speaks wire version {}",
            self.found, self.spoken
        )
    }
}

impl std::error::Error for OtherVersion {}

/// `Foreign::read` interprets foreign-version headers using the local wire layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Foreign {
    pub client_nonce: [u8; 16],
    pub request: u64,
    pub tagged: bool,
}

impl Foreign {
    pub fn read(bytes: &[u8], truncated: bool) -> Option<Self> {
        let head = bytes.first_chunk::<HEADER_LEN>().filter(|_| !truncated)?;
        let version = be16(head, VERSION_AT);
        let framed = head[..8] == MAGIC && usize::from(be16(head, HEADER_LEN_AT)) == HEADER_LEN;
        (framed && version != VERSION).then(|| Self {
            client_nonce: std::array::from_fn(|at| head[CLIENT_NONCE_AT + at]),
            request: be64(head, REQUEST_AT),
            tagged: head[TAG_AT..] != [0; 16],
        })
    }

    pub fn answer(&self) -> [u8; HEADER_LEN] {
        let mut out = [0; HEADER_LEN];
        out[..8].copy_from_slice(&MAGIC);
        out[VERSION_AT..VERSION_AT + 2].copy_from_slice(&VERSION.to_be_bytes());
        out[HEADER_LEN_AT..HEADER_LEN_AT + 2].copy_from_slice(&(HEADER_LEN as u16).to_be_bytes());
        out[CLIENT_NONCE_AT..CLIENT_NONCE_AT + 16].copy_from_slice(&self.client_nonce);
        out[REQUEST_AT..REQUEST_AT + 8].copy_from_slice(&self.request.to_be_bytes());
        out
    }
}

/// A datagram whose header passed every check through the header crc, and its body, whose crc is still unchecked.
///
/// It holds the kind and borrows the datagram's header and body, and [`header`](Self::header) decodes the fields from the header bytes on each call, so parsing writes no decoded header and a frame is 32 bytes to move.
#[derive(Debug, Clone, Copy)]
pub struct Frame<'b> {
    kind: Kind,
    head: &'b [u8; HEADER_LEN],
    /// The datagram behind its header: the body, and for PUT DATA the header tag and the pad ahead of the body.
    rest: &'b [u8],
}

fn be16(bytes: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([bytes[at], bytes[at + 1]])
}

#[inline]
pub(super) fn be32(bytes: &[u8], at: usize) -> u32 {
    let mut word = [0; 4];
    word.copy_from_slice(&bytes[at..at + 4]);
    u32::from_be_bytes(word)
}

#[inline]
pub(super) fn be64(bytes: &[u8], at: usize) -> u64 {
    let mut word = [0; 8];
    word.copy_from_slice(&bytes[at..at + 8]);
    u64::from_be_bytes(word)
}

#[inline]
pub(super) fn array<const N: usize>(bytes: &[u8], at: usize) -> [u8; N] {
    let mut out = [0; N];
    out.copy_from_slice(&bytes[at..at + N]);
    out
}

/// Folds the header crc over `[0, 176)` with the crc field read as zero.
fn header_crc(crc: Crc32c, header: &[u8; HEADER_LEN]) -> u32 {
    // The crc field is the low half of its little-endian word.
    let mut running = crc.start();
    running.update_words_masked::<{ AUTHENTICATED_LEN / 8 }, { HEADER_CRC_AT / 8 }>(
        words(&header[..AUTHENTICATED_LEN]),
        !0xFFFF_FFFF,
    );
    running.finish()
}

/// The header crc of `head` for [`parse`] to compare: on aarch64 the fold runs now, so the kind checks after it run beside its latency; elsewhere it runs when called, after the kind checks, so a header they refuse skips it.
#[inline(always)]
fn header_fold(crc: Crc32c, head: &[u8; HEADER_LEN]) -> impl Fn() -> u32 {
    #[cfg(target_arch = "aarch64")]
    {
        let computed = header_crc(crc, head);
        move || computed
    }
    #[cfg(not(target_arch = "aarch64"))]
    {
        move || header_crc(crc, head)
    }
}

/// `words` panics if `bytes` holds fewer than `N` eight-byte words; debug builds also require `bytes.len()` to be a multiple of eight.
#[inline(always)]
fn words<const N: usize>(bytes: &[u8]) -> &[[u8; 8]; N] {
    let (words, rest) = bytes.as_chunks::<8>();
    debug_assert!(rest.is_empty());
    words
        .first_chunk::<N>()
        .expect("a word count the caller sized the slice for")
}

fn body_crc<'s>(crc: Crc32c, pieces: impl IntoIterator<Item = &'s [u8]>) -> u32 {
    let mut running = crc.start();
    for piece in pieces {
        if !piece.is_empty() {
            running.update(piece);
        }
    }
    running.finish()
}

/// Checks one datagram of `bytes`, received with the transport's `truncated` flag, through its header crc.
///
/// The branch-light path accepts only headers the ordered checks accept; `checked` reports the first failing check in the processing order.
///
/// # Errors
///
/// The first failing check, in the module's processing order.
pub fn parse(crc: Crc32c, bytes: &[u8], truncated: bool) -> Result<Frame<'_>, FrameError> {
    if !truncated && let Some((head, rest)) = bytes.split_first_chunk::<HEADER_LEN>() {
        let fold = header_fold(crc, head);
        if let Some(kind) = canonical(head, rest)
            && fold() == be32(head, HEADER_CRC_AT)
        {
            return Ok(Frame { kind, head, rest });
        }
    }
    checked(crc, bytes, truncated)
}

/// `accepted_put_data` relies on [`parse`] having validated the datagram. Callers supply its header as `head` and the bytes after the header as `rest`. `accepted_put_data` returns `None` if `head` identifies another frame kind or `rest` is shorter than the PUT DATA lead.
#[inline]
pub(super) fn accepted_put_data<'b>(
    head: &'b [u8; HEADER_LEN],
    rest: &'b [u8],
) -> Option<Frame<'b>> {
    let kind = Kind::PutData;
    let whole = head[KIND_AT] == kind as u8 && rest.len() >= lead_len(kind, head);
    whole.then_some(Frame { kind, head, rest })
}

/// The frame of a header that stands apart from the bytes behind it, for a cell's client that takes a DATA frame in pieces.
#[cfg(any(test, feature = "measure"))]
pub(crate) fn parse_apart<'b>(
    crc: Crc32c,
    head: &'b [u8; HEADER_LEN],
    rest: &'b [u8],
) -> Option<Frame<'b>> {
    let fold = header_fold(crc, head);
    let kind = canonical(head, rest)?;
    (fold() == be32(head, HEADER_CRC_AT)).then_some(Frame { kind, head, rest })
}

#[inline(always)]
pub(super) fn canonical_put_data(crc: Crc32c, bytes: &[u8], truncated: bool) -> Option<Frame<'_>> {
    let kind = Kind::PutData;
    let (head, rest) = bytes.split_first_chunk::<HEADER_LEN>()?;
    if truncated || head[KIND_AT] != kind as u8 {
        return None;
    }
    let fold = header_fold(crc, head);
    let holds = canonical_as(kind, head, rest) && fold() == be32(head, HEADER_CRC_AT);
    holds.then_some(Frame { kind, head, rest })
}

#[inline(always)]
pub(super) fn following_put_data<'b>(
    crc: Crc32c,
    before: &[u8; HEADER_LEN],
    bytes: &'b [u8],
) -> Option<Frame<'b>> {
    let (head, rest) = bytes.split_first_chunk::<HEADER_LEN>()?;
    if !same_upload(before, head) {
        return None;
    }
    let fold = header_fold(crc, head);
    let (index, count) = (be32(head, INDEX_AT), be32(head, COUNT_AT));
    let (datagram, total) = (be32(head, DATAGRAM_AT), be64(head, TOTAL_AT));
    let body = rest.get(lead_len(Kind::PutData, head)..)?;
    let holds = datagram as usize == body.len()
        && index < count
        && put_range(index, be64(head, OFFSET_AT), datagram, total)
        && fold() == be32(head, HEADER_CRC_AT);
    let kind = Kind::PutData;
    holds.then_some(Frame { kind, head, rest })
}

const SHARED: [u8; HEADER_LEN] = {
    let own = [
        (SEQUENCE_AT, ALLOCATION_AT),
        (INDEX_AT, COUNT_AT),
        (OFFSET_AT + 2, GRANT_AT),
        (HEADER_CRC_AT, EPOCH_AT),
        (TAG_AT, HEADER_LEN),
    ];
    let mut shared = [u8::MAX; HEADER_LEN];
    let mut field = 0;
    while field < own.len() {
        let (mut at, end) = own[field];
        while at < end {
            shared[at] = 0;
            at += 1;
        }
        field += 1;
    }
    shared
};

#[inline(always)]
pub(super) fn same_upload(before: &[u8; HEADER_LEN], head: &[u8; HEADER_LEN]) -> bool {
    let apart = |at: usize| (before[at] ^ head[at]) & SHARED[at];
    (0..HEADER_LEN).fold(0, |all, at| all | apart(at)) == 0
}

#[inline(always)]
pub(super) fn principal_and_key_epoch(header: &[u8; AUTHENTICATED_LEN]) -> (u32, u32) {
    (be32(header, PRINCIPAL_AT), be32(header, KEY_EPOCH_AT))
}

/// The sequence field of one unparsed frame header, trusted only after [`parse`] and authentication pass. `bytes` starts at the header: a lone datagram or one frame of a packed datagram.
#[inline]
pub(super) fn raw_sequence(bytes: &[u8]) -> Option<u64> {
    bytes
        .get(SEQUENCE_AT..SEQUENCE_AT + 8)
        .map(|field| be64(field, 0))
}

/// The body crc field of a datagram that holds a whole header: the crc32c of the datagram's body once [`Frame::check_body`] passed on the frame [`parse`] made of the same bytes.
///
/// # Panics
///
/// - If `bytes` ends before the field does.
pub(super) fn raw_body_crc(bytes: &[u8]) -> u32 {
    be32(bytes, BODY_CRC_AT)
}

/// Callers may trust the fragment index only after [`parse`] and authentication succeed on the same datagram.
///
/// # Panics
///
/// - If `bytes` ends before the field does.
pub(super) fn raw_index(bytes: &[u8]) -> u32 {
    be32(bytes, INDEX_AT)
}

/// Callers can read the fragment count and flags before header validation. `raw_count_and_flags` returns `None` when `bytes.len() < COUNT_AT + 4`.
#[inline]
pub(super) fn raw_count_and_flags(bytes: &[u8]) -> Option<(u32, u8)> {
    bytes
        .get(..COUNT_AT + 4)
        .map(|head| (be32(head, COUNT_AT), head[FLAGS_AT]))
}

/// The kind of a whole 192-byte header that passes every check [`checked`] makes from the magic through the field constraints, else `None`; [`parse`] applies the truncation flag and the 192-byte minimum before it.
///
/// It tests the constraints of the fixed-field checks and of [`check_kind`] in one combined pass, combining each kind's zero fields into one value, so a canonical header costs few branches. It accepts only what those checks accept; `None` sends the datagram to [`checked`], which names the failure.
#[inline(always)]
pub(super) fn canonical(head: &[u8; HEADER_LEN], rest: &[u8]) -> Option<Kind> {
    let kind = Kind::from_wire(head[KIND_AT])?;
    canonical_as(kind, head, rest).then_some(kind)
}

#[inline(always)]
fn canonical_as(kind: Kind, head: &[u8; HEADER_LEN], rest: &[u8]) -> bool {
    // Read little-endian, each word keeps its fields' bytes in place: a 4-byte field at word offset 0 is the low half, and a word is zero exactly when every field in it is.
    let word = |at: usize| u64::from_le_bytes(array(head, at));
    // The word at 8 holds the version in bytes 0 and 1, the kind in byte 2, the flags in byte 3, the header length in bytes 4 and 5 and the reserved field in bytes 6 and 7.
    let [high, low] = VERSION.to_be_bytes();
    let fixed = u64::from_le_bytes([high, low, 0, 0, 0, HEADER_LEN as u8, 0, 0]);
    let cut = if kind == Kind::Ready { 0xFFFF << 48 } else { 0 };
    let hello = kind == Kind::Hello;
    let datagram = be32(head, DATAGRAM_AT);
    let Some(body) = rest.get(lead_len(kind, head)..) else {
        return false;
    };
    let common = word(0) == u64::from_le_bytes(MAGIC)
        && word(VERSION_AT) & !(0xFF << 16 | u64::from(PUT_AHEAD) << 24 | cut) == fixed
        && usize::try_from(datagram).is_ok_and(|len| len == body.len())
        && word(CLIENT_NONCE_AT) | word(CLIENT_NONCE_AT + 8) != 0
        // HELLO has both the owner nonce and the epoch zero; every other kind has both nonzero.
        && u8::from(word(OWNER_NONCE_AT) | word(OWNER_NONCE_AT + 8) == 0)
            + u8::from(word(EPOCH_AT) == 0)
            == if hello { 2 } else { 0 }
        // The status word's bytes 2 and 3 are the reserved field after the status.
        && (word(STATUS_AT) & 0xFFFF_0000 == 0 || kind == Kind::Ready);
    if !common {
        return false;
    }
    // Each field is read where an arm tests it, so the match carries the kind alone across its arms.
    let status = || be16(head, STATUS_AT);
    let grant = || be32(head, GRANT_AT);
    let index = || be32(head, INDEX_AT);
    let count = || be32(head, COUNT_AT);
    let total = || be64(head, TOTAL_AT);
    let offset = || be64(head, OFFSET_AT);
    let serial = || word(ALLOCATION_AT) != 0;
    let flagged = head[FLAGS_AT] != 0;
    // The status word is the status, the reserved field checked above and the remaining duration; the datagram word is the datagram length then the grant; the index word is the index then the count.
    let status_word = || word(STATUS_AT);
    let status_only = || word(STATUS_AT) & 0xFFFF;
    let remaining_set = || word(STATUS_AT) >> 32 != 0;
    let datagram_only = || word(DATAGRAM_AT) & 0xFFFF_FFFF;
    let grant_only = || word(DATAGRAM_AT) >> 32;
    let index_only = || word(INDEX_AT) & 0xFFFF_FFFF;
    // The total, both lengths, the index, the count and the offset, then with the allocation.
    let shape = || word(TOTAL_AT) | word(METADATA_AT) | word(INDEX_AT) | word(OFFSET_AT);
    let object = || word(ALLOCATION_AT) | shape();
    let manifest = || manifest_at(head);
    let holds = match kind {
        Kind::WhoHolds
        | Kind::Holder
        | Kind::WrongOwner
        | Kind::Heartbeat
        | Kind::Probe
        | Kind::ProbeReply => {
            let key = word(KEY_AT) | word(KEY_AT + 8) | word(KEY_AT + 16) | word(KEY_AT + 24);
            key | object() | grant_only() | status_word() == 0
                && super::ownership::OwnershipBody::admits(kind, body)
        }
        Kind::Hello | Kind::Challenge | Kind::Confirm | Kind::Ready => {
            let key = word(KEY_AT) | word(KEY_AT + 8) | word(KEY_AT + 16) | word(KEY_AT + 24);
            let control = if kind == Kind::Ready {
                super::ownership::ReadyBody::admits(body)
            } else {
                body.len() == BOOTSTRAP_BODY_LEN
                    && (1..=MAX_SLOT_CAP).contains(&be32(body, 0))
                    && (1..=MAX_WINDOW).contains(&be32(body, 4))
            };
            let status = status_word() & !0xFFFF_0000;
            word(REQUEST_AT) | key | object() | grant_only() | status == 0 && control
        }
        Kind::Get => {
            word(ALLOCATION_AT)
                | word(TOTAL_AT)
                | word(INDEX_AT)
                | word(OFFSET_AT)
                | datagram_only()
                | status_only()
                == 0
                && (1..=MAX_WINDOW).contains(&grant())
                && remaining_set()
        }
        Kind::Ack => {
            status_word() | datagram_only() == 0
                && index() <= count()
                && mask_within(offset(), index(), count())
                && manifest()
        }
        Kind::Data => {
            status_word() | grant_only() == 0
                && (index() < count() || word(INDEX_AT) == 0)
                && manifest()
                && offset() == u64::from(index()) * u64::from(FRAGMENT_LEN)
                && u64::from(datagram) == (total() - offset()).min(u64::from(FRAGMENT_LEN))
        }
        Kind::PutData => {
            serial() != flagged
                && status_word() | grant_only() == 0
                && lengths_at(head)
                && put_fragment(index(), count(), offset(), datagram, total())
        }
        // PUT BEGIN carries the FILL's version in the offset field.
        Kind::PutBegin => {
            let object = word(ALLOCATION_AT) | word(TOTAL_AT) | word(METADATA_AT) | word(INDEX_AT);
            object | word(DATAGRAM_AT) | status_only() == 0 && remaining_set()
        }
        Kind::Invalidate | Kind::Invalidated => {
            word(TOTAL_AT) | word(METADATA_AT) | word(INDEX_AT) | word(DATAGRAM_AT) | status_word()
                == 0
                && be64(head, ALLOCATION_AT) <= offset()
        }
        Kind::PutAuthority => serial() && shape() | word(DATAGRAM_AT) | status_word() == 0,
        Kind::PutPrepare => {
            serial() != flagged
                && index_only() | datagram_only() | status_only() == 0
                && remaining_set()
                && put_grant(grant(), 0, count())
                && (grant() != 0 || word(OFFSET_AT) == 0)
                && lengths_at(head)
                && put_cut(offset(), count(), total())
        }
        Kind::PutReady => {
            serial()
                && index_only() | datagram_only() | status_word() == 0
                && put_grant(grant(), 0, count())
                && lengths_at(head)
                && put_cut(offset(), count(), total())
        }
        Kind::PutAck => {
            serial()
                && status_word() | datagram_only() == 0
                && index() <= count()
                && put_grant(grant(), index(), count())
                && mask_within(offset(), index(), grant())
                && lengths_at(head)
                && put_count(count(), total())
        }
        Kind::PutResult => {
            serial()
                && index_only() | word(OFFSET_AT) | word(DATAGRAM_AT) | status_word() == 0
                && manifest()
        }
        // PARKED carries no status, which `status_listed` holds to zero, and its other fields are a GET ERROR's.
        Kind::Error | Kind::Cancel | Kind::Parked | Kind::PutError | Kind::PutCancel => {
            let zeroed = if kind.is_put() { shape() } else { object() };
            zeroed | word(DATAGRAM_AT) == 0 && !remaining_set() && status_listed(kind, status())
        }
    };
    let flag = !flagged || matches!(kind, Kind::PutPrepare | Kind::PutReady | Kind::PutData);
    holds && flag
}

/// The header fields of `head`, read at their offsets.
#[inline(always)]
fn decode(kind: Kind, head: &[u8; HEADER_LEN]) -> Header {
    Header {
        kind,
        principal: be32(head, PRINCIPAL_AT),
        key_epoch: be32(head, KEY_EPOCH_AT),
        owner_nonce: array(head, OWNER_NONCE_AT),
        client_nonce: array(head, CLIENT_NONCE_AT),
        request: be64(head, REQUEST_AT),
        sequence: be64(head, SEQUENCE_AT),
        allocation: be64(head, ALLOCATION_AT),
        total: be64(head, TOTAL_AT),
        metadata_len: be32(head, METADATA_AT),
        body_len: be32(head, BODY_AT),
        index: be32(head, INDEX_AT),
        count: be32(head, COUNT_AT),
        offset: be64(head, OFFSET_AT),
        datagram_len: be32(head, DATAGRAM_AT),
        grant: be32(head, GRANT_AT),
        status: be16(head, STATUS_AT),
        remaining_ms: be32(head, REMAINING_AT),
        key: array(head, KEY_AT),
        epoch: be64(head, EPOCH_AT),
        tag: array(head, TAG_AT),
        flags: head[FLAGS_AT],
        put_ahead: be16(head, STATUS_RESERVED_AT),
        cut_ahead: be16(head, RESERVED_AT),
    }
}

/// Applies every check of the processing order to `bytes` and returns the first failure, or the frame when none fails.
#[cold]
#[inline(never)]
pub(super) fn checked(crc: Crc32c, bytes: &[u8], truncated: bool) -> Result<Frame<'_>, FrameError> {
    if truncated {
        return Err(FrameError::Truncated);
    }
    let Some((head, rest)) = bytes.split_first_chunk::<HEADER_LEN>() else {
        return Err(FrameError::Short { len: bytes.len() });
    };
    if bytes[..8] != MAGIC {
        return Err(FrameError::Magic);
    }
    let header_len = be16(bytes, HEADER_LEN_AT);
    if usize::from(header_len) != HEADER_LEN {
        return Err(FrameError::HeaderLen { found: header_len });
    }
    let found = be16(bytes, VERSION_AT);
    if found != VERSION {
        return Err(FrameError::Version { found });
    }
    let kind = Kind::from_wire(bytes[KIND_AT]).ok_or(FrameError::Kind {
        found: bytes[KIND_AT],
    })?;
    let words = be16(bytes, RESERVED_AT) | be16(bytes, STATUS_RESERVED_AT);
    spare(kind, bytes[FLAGS_AT], words)?;
    let datagram_len = be32(bytes, DATAGRAM_AT);
    // A datagram holds its header, its frame's lead and exactly the declared body.
    let body = rest
        .get(lead_len(kind, head)..)
        .filter(|body| datagram_len as usize == body.len())
        .ok_or(FrameError::DatagramLen {
            declared: datagram_len,
            received: rest.len().saturating_sub(lead_len(kind, head)),
        })?;
    check_kind(&decode(kind, head), body).map_err(|field| bad(kind, field))?;
    let stored = be32(bytes, HEADER_CRC_AT);
    let computed = header_crc(crc, head);
    if stored != computed {
        return Err(FrameError::HeaderCrc { stored, computed });
    }
    Ok(Frame { kind, head, rest })
}

/// Bytes between a frame's header and its body: for PUT DATA the [`HEADER_TAG_LEN`] bytes of the header tag and the pad [`put_pad`] gives the header, and zero for every other kind.
#[inline(always)]
fn lead_len(kind: Kind, head: &[u8; HEADER_LEN]) -> usize {
    if kind == Kind::PutData {
        let offset = be64(head, OFFSET_AT);
        HEADER_TAG_LEN + put_pad(offset, be32(head, COUNT_AT))
    } else {
        0
    }
}

/// The offset of a PUT DATA datagram's body, behind its header, its header tag and its pad.
///
/// # Panics
///
/// - If `bytes` ends before the header does.
#[inline]
pub(super) fn put_body_at(bytes: &[u8]) -> usize {
    let head = bytes
        .first_chunk()
        .expect("a datagram holds a whole header");
    HEADER_LEN + lead_len(Kind::PutData, head)
}

/// The header of a PUT DATA datagram that passed [`parse`], from the datagram's own bytes.
///
/// # Panics
///
/// - If `bytes` ends before the header does.
#[inline(always)]
pub(super) fn put_data_header(bytes: &[u8]) -> Header {
    let head = bytes
        .first_chunk()
        .expect("a datagram holds a whole header");
    decode(Kind::PutData, head)
}

#[inline(always)]
fn bad(kind: Kind, field: Field) -> FrameError {
    FrameError::Field { kind, field }
}

/// The first of `fields` whose value is nonzero.
#[inline(always)]
fn zeros(fields: &[(Field, u64)]) -> Result<(), Field> {
    match fields.iter().find(|(_, value)| *value != 0) {
        Some(&(field, _)) => Err(field),
        None => Ok(()),
    }
}

#[inline(always)]
fn require(holds: bool, field: Field) -> Result<(), Field> {
    if holds { Ok(()) } else { Err(field) }
}

/// Checks every field constraint of `header`'s kind, in a fixed order per kind, and names the first field that breaks one; for a bootstrap or ownership kind, `body` is the whole datagram body, and its length matches `datagram_len`. The result fits a register, which the caller widens to a [`FrameError`].
///
/// It and its field helpers carry `#[inline(always)]`, so each caller, the encoder included, runs the checks beside its own loads of the header.
#[inline(always)]
fn check_kind(header: &Header, body: &[u8]) -> Result<(), Field> {
    let kind = header.kind;
    require(header.client_nonce != [0; 16], Field::ClientNonce)?;
    let hello = kind == Kind::Hello;
    require(hello == (header.owner_nonce == [0; 16]), Field::OwnerNonce)?;
    require(hello == (header.epoch == 0), Field::Epoch)?;
    require(status_listed(kind, header.status), Field::Status)?;
    let datagram = u64::from(header.datagram_len);
    let (grant, remaining) = (u64::from(header.grant), u64::from(header.remaining_ms));
    // The offset field carries a PUT BEGIN's version and an INVALIDATE's high end.
    let unversioned = Header {
        offset: 0,
        ..*header
    };
    match kind {
        Kind::WhoHolds
        | Kind::Holder
        | Kind::WrongOwner
        | Kind::Heartbeat
        | Kind::Probe
        | Kind::ProbeReply => {
            no_object(header)?;
            require(header.key == [0; 32], Field::Key)?;
            zeros(&[(Field::Grant, grant), (Field::Remaining, remaining)])?;
            super::ownership::OwnershipBody::decode(kind, body)
                .map(|_| ())
                .map_err(Field::Body)
        }
        Kind::Hello | Kind::Challenge | Kind::Confirm | Kind::Ready => {
            zeros(&[(Field::Request, header.request)])?;
            require(header.key == [0; 32], Field::Key)?;
            no_object(header)?;
            zeros(&[(Field::Grant, grant), (Field::Remaining, remaining)])?;
            if kind == Kind::Ready {
                return super::ownership::ReadyBody::decode(body)
                    .map(|_| ())
                    .map_err(Field::Body);
            }
            require(body.len() == BOOTSTRAP_BODY_LEN, Field::DatagramLen)?;
            let (slots, window) = (be32(body, 0), be32(body, 4));
            require((1..=MAX_SLOT_CAP).contains(&slots), Field::SlotCap)?;
            require((1..=MAX_WINDOW).contains(&window), Field::WindowCap)
        }
        Kind::Get => {
            zeros(&[
                (Field::DatagramLen, datagram),
                (Field::Allocation, header.allocation),
                (Field::Total, header.total),
                (Field::Index, u64::from(header.index)),
                (Field::Count, u64::from(header.count)),
                (Field::Offset, header.offset),
            ])?;
            require((1..=MAX_WINDOW).contains(&header.grant), Field::Grant)?;
            require(header.remaining_ms != 0, Field::Remaining)
        }
        Kind::Ack => {
            manifest(header)?;
            zeros(&[
                (Field::Remaining, remaining),
                (Field::DatagramLen, datagram),
            ])?;
            require(
                mask_within(header.offset, header.index, header.count),
                Field::Offset,
            )?;
            require(header.index <= header.count, Field::Index)
        }
        Kind::Data => {
            manifest(header)?;
            zeros(&[(Field::Remaining, remaining), (Field::Grant, grant)])?;
            fragment(header)
        }
        Kind::PutData => {
            unnamed(header)?;
            lengths(header)?;
            zeros(&[(Field::Remaining, remaining), (Field::Grant, grant)])?;
            put_fragment_fields(header)
        }
        Kind::Error | Kind::Cancel | Kind::Parked | Kind::PutError | Kind::PutCancel => {
            zeros(&[(Field::DatagramLen, datagram)])?;
            // A PUT's error or cancel may precede its serial, so its allocation field is free.
            if kind.is_put() {
                no_shape(header)?;
            } else {
                no_object(header)?;
            }
            zeros(&[(Field::Grant, grant), (Field::Remaining, remaining)])
        }
        Kind::PutBegin => {
            zeros(&[(Field::DatagramLen, datagram)])?;
            no_object(&unversioned)?;
            zeros(&[(Field::Grant, grant)])?;
            require(header.remaining_ms != 0, Field::Remaining)
        }
        Kind::Invalidate | Kind::Invalidated => {
            no_shape(&unversioned)?;
            zeros(&[
                (Field::DatagramLen, datagram),
                (Field::Grant, grant),
                (Field::Remaining, remaining),
            ])?;
            require(header.allocation <= header.offset, Field::Offset)
        }
        Kind::PutAuthority => {
            serial(header)?;
            zeros(&[(Field::DatagramLen, datagram)])?;
            no_shape(header)?;
            zeros(&[(Field::Grant, grant), (Field::Remaining, remaining)])
        }
        Kind::PutPrepare => {
            unnamed(header)?;
            lengths(header)?;
            require(header.offset < u64::from(FRAGMENT_LEN), Field::Offset)?;
            require(header.grant != 0 || header.offset == 0, Field::Offset)?;
            require(
                put_cut(header.offset, header.count, header.total),
                Field::Count,
            )?;
            zeros(&[
                (Field::DatagramLen, datagram),
                (Field::Index, u64::from(header.index)),
            ])?;
            require(put_grant(header.grant, 0, header.count), Field::Grant)?;
            require(header.remaining_ms != 0, Field::Remaining)
        }
        Kind::PutReady => {
            serial(header)?;
            lengths(header)?;
            require(header.offset < u64::from(FRAGMENT_LEN), Field::Offset)?;
            require(
                put_cut(header.offset, header.count, header.total),
                Field::Count,
            )?;
            zeros(&[
                (Field::DatagramLen, datagram),
                (Field::Index, u64::from(header.index)),
                (Field::Remaining, remaining),
            ])?;
            require(put_grant(header.grant, 0, header.count), Field::Grant)
        }
        Kind::PutAck => {
            serial(header)?;
            lengths(header)?;
            require(put_count(header.count, header.total), Field::Count)?;
            zeros(&[
                (Field::Remaining, remaining),
                (Field::DatagramLen, datagram),
            ])?;
            require(header.index <= header.count, Field::Index)?;
            require(
                put_grant(header.grant, header.index, header.count),
                Field::Grant,
            )?;
            require(
                mask_within(header.offset, header.index, header.grant),
                Field::Offset,
            )
        }
        Kind::PutResult => {
            serial(header)?;
            manifest(header)?;
            zeros(&[
                (Field::DatagramLen, datagram),
                (Field::Index, u64::from(header.index)),
                (Field::Offset, header.offset),
                (Field::Grant, grant),
                (Field::Remaining, remaining),
            ])
        }
    }
}

#[inline(never)]
fn ordered(header: &Header, body: &[u8]) -> Result<(), FrameError> {
    spare(
        header.kind,
        header.flags,
        header.put_ahead | header.cut_ahead,
    )?;
    check_kind(header, body).map_err(|field| bad(header.kind, field))
}

#[inline(always)]
fn spare(kind: Kind, flags: u8, words: u16) -> Result<(), FrameError> {
    let flagged = matches!(kind, Kind::PutPrepare | Kind::PutReady | Kind::PutData);
    if flags & !PUT_AHEAD != 0 || (flags != 0 && !flagged) {
        return Err(FrameError::Flags { found: flags });
    }
    if words != 0 && kind != Kind::Ready {
        return Err(FrameError::Reserved);
    }
    Ok(())
}

/// A `true` result satisfies every [`check_kind`] check for `header` and `body`; on `false` the encoder calls [`ordered`], which accepts the header or names the failure.
#[inline(always)]
fn encodable(header: &Header, body: &[u8]) -> bool {
    let h = header;
    let session =
        h.client_nonce != [0; 16] && h.owner_nonce != [0; 16] && h.epoch != 0 && h.status == 0;
    let lengths = || h.total == u64::from(h.metadata_len) + u64::from(h.body_len);
    let manifest = || lengths() && u64::from(h.count) == FragmentGeometry::fragments(h.total);
    let control = || {
        h.allocation | h.total | h.offset == 0
            && h.metadata_len | h.body_len | h.index | h.count | h.grant | h.remaining_ms == 0
            && h.key == [0; 32]
    };
    session
        && spare(h.kind, h.flags, h.put_ahead | h.cut_ahead).is_ok()
        && match h.kind {
            Kind::WhoHolds
            | Kind::Holder
            | Kind::WrongOwner
            | Kind::Heartbeat
            | Kind::Probe
            | Kind::ProbeReply => {
                control() && super::ownership::OwnershipBody::admits(h.kind, body)
            }
            Kind::Ready => h.request == 0 && control() && super::ownership::ReadyBody::admits(body),
            Kind::Data => {
                h.remaining_ms | h.grant == 0
                    && (h.index < h.count || h.index | h.count == 0)
                    && manifest()
                    && h.offset == u64::from(h.index) * u64::from(FRAGMENT_LEN)
                    && u64::from(h.datagram_len)
                        == (h.total - h.offset).min(u64::from(FRAGMENT_LEN))
            }
            Kind::PutData => {
                (h.allocation == 0) == (h.flags != 0)
                    && h.remaining_ms | h.grant == 0
                    && lengths()
                    && put_fragment(h.index, h.count, h.offset, h.datagram_len, h.total)
            }
            Kind::Ack => {
                h.remaining_ms | h.datagram_len == 0
                    && h.index <= h.count
                    && mask_within(h.offset, h.index, h.count)
                    && manifest()
            }
            Kind::PutAck => {
                h.allocation != 0
                    && h.remaining_ms | h.datagram_len == 0
                    && h.index <= h.count
                    && put_grant(h.grant, h.index, h.count)
                    && mask_within(h.offset, h.index, h.grant)
                    && lengths()
                    && put_count(h.count, h.total)
            }
            Kind::Get => {
                h.allocation | h.total | h.offset == 0
                    && h.index | h.count | h.datagram_len == 0
                    && (1..=MAX_WINDOW).contains(&h.grant)
                    && h.remaining_ms != 0
            }
            // PUT BEGIN carries the FILL's version in the offset field.
            Kind::PutBegin => {
                h.allocation | h.total == 0
                    && h.metadata_len | h.body_len | h.index | h.count == 0
                    && h.datagram_len | h.grant == 0
                    && h.remaining_ms != 0
            }
            Kind::PutAuthority => {
                h.allocation != 0
                    && h.total | h.offset == 0
                    && h.metadata_len | h.body_len | h.index | h.count == 0
                    && h.datagram_len | h.grant | h.remaining_ms == 0
            }
            Kind::PutReady => {
                h.allocation != 0
                    && h.index | h.datagram_len | h.remaining_ms == 0
                    && put_grant(h.grant, 0, h.count)
                    && lengths()
                    && put_cut(h.offset, h.count, h.total)
            }
            Kind::PutPrepare => {
                (h.allocation == 0) == (h.flags != 0)
                    && h.index | h.datagram_len == 0
                    && put_grant(h.grant, 0, h.count)
                    && (h.grant != 0 || h.offset == 0)
                    && h.remaining_ms != 0
                    && lengths()
                    && put_cut(h.offset, h.count, h.total)
            }
            Kind::PutResult => {
                h.allocation != 0
                    && h.offset == 0
                    && h.index | h.datagram_len | h.grant == 0
                    && h.remaining_ms == 0
                    && manifest()
            }
            _ => false,
        }
}

/// [`Status`] states the values that each kind takes.
#[inline(always)]
fn status_listed(kind: Kind, status: u16) -> bool {
    match kind {
        Kind::Cancel | Kind::PutCancel => {
            matches!(
                Status::from_wire(status),
                Some(Status::Cancelled | Status::TimedOut)
            )
        }
        Kind::Error => Status::from_wire(status).is_some_and(Status::is_get),
        Kind::PutError => Status::from_wire(status).is_some(),
        _ => status == 0,
    }
}

/// Whether the header at `head` carries a manifest: the total is the sum of the two lengths, and the count is the total's fragment count.
#[inline(always)]
fn manifest_at(head: &[u8; HEADER_LEN]) -> bool {
    lengths_at(head)
        && u64::from(be32(head, COUNT_AT)) == FragmentGeometry::fragments(be64(head, TOTAL_AT))
}

#[inline(always)]
fn lengths_at(head: &[u8; HEADER_LEN]) -> bool {
    be64(head, TOTAL_AT) == u64::from(be32(head, METADATA_AT)) + u64::from(be32(head, BODY_AT))
}

/// A PUT READY's offset field holds `short`, the bytes its upload's first fragment is shorter than [`FRAGMENT_LEN`]. `put_cut` returns whether `short` is below [`FRAGMENT_LEN`] and `count` is the fragment count of `total` bytes under that first fragment.
#[inline(always)]
fn put_cut(short: u64, count: u32, total: u64) -> bool {
    let len = u64::from(FRAGMENT_LEN);
    short < len && u64::from(count) == FragmentGeometry::cut_fragments((len - short) as u32, total)
}

/// For PUT ACK, `put_count` accepts `count` if it equals either the minimum or the maximum fragment count for `total` bytes. A first-fragment length of [`FRAGMENT_LEN`] yields the minimum; a length of 1 yields the maximum.
#[inline(always)]
fn put_count(count: u32, total: u64) -> bool {
    let count = u64::from(count);
    count == FragmentGeometry::fragments(total)
        || count == FragmentGeometry::cut_fragments(1, total)
}

/// The PUT DATA offset field stores the fragment's payload offset (`start`) in its low 48 bits and the first fragment's byte deficit (`FRAGMENT_LEN - first`) in its high 16 bits. `first` must be in `1..=FRAGMENT_LEN`.
#[inline(always)]
pub(crate) fn put_offset(start: u64, first: u32) -> u64 {
    debug_assert!(start >> PUT_SHORT_SHIFT == 0 && (1..=FRAGMENT_LEN).contains(&first));
    start | u64::from(FRAGMENT_LEN - first) << PUT_SHORT_SHIFT
}

/// `put_placed` decodes the PUT DATA offset field as `(first fragment length, payload offset)`. It returns `Some` for lengths in `1..=FRAGMENT_LEN` and `None` for larger encoded deficits (`short >= FRAGMENT_LEN`).
#[inline(always)]
pub(super) fn put_placed(offset: u64) -> Option<(u32, u64)> {
    let short = offset >> PUT_SHORT_SHIFT;
    let start = offset & ((1 << PUT_SHORT_SHIFT) - 1);
    (short < u64::from(FRAGMENT_LEN)).then(|| (FRAGMENT_LEN - short as u32, start))
}

const PUT_SHORT_SHIFT: u32 = 48;

#[inline(always)]
pub(crate) fn put_pad(offset: u64, count: u32) -> usize {
    let short = offset >> PUT_SHORT_SHIFT;
    let first = offset << (u64::BITS - PUT_SHORT_SHIFT) == 0;
    if first && count > 1 && short < u64::from(FRAGMENT_LEN) {
        short as usize
    } else {
        0
    }
}

/// Whether a PUT DATA frame's index, count, offset and body length are one fragment of a `total`-byte upload under the first fragment the frame names.
#[inline(always)]
fn put_fragment(index: u32, count: u32, offset: u64, datagram: u32, total: u64) -> bool {
    let Some((first, _)) = put_placed(offset) else {
        return false;
    };
    if index >= count || u64::from(count) != FragmentGeometry::cut_fragments(first, total) {
        return false;
    }
    put_range(index, offset, datagram, total)
}

#[inline(always)]
fn put_range(index: u32, offset: u64, datagram: u32, total: u64) -> bool {
    put_placed(offset).is_some_and(|(first, start)| {
        let range = FragmentGeometry::cut_fragment(first, index, total);
        start == range.start && u64::from(datagram) == range.end - range.start
    })
}

/// Whether a PUT's cumulative `grant` lies between the receipt `base` and the `count`, at most [`MAX_WINDOW`] fragments above the base.
#[inline(always)]
fn put_grant(grant: u32, base: u32, count: u32) -> bool {
    base <= grant && grant <= count && grant - base <= MAX_WINDOW
}

/// The kinds that call this name their fill attempt by a nonzero serial in the allocation field.
#[inline(always)]
fn serial(header: &Header) -> Result<(), Field> {
    require(header.allocation != 0, Field::Allocation)
}

#[inline(always)]
fn unnamed(header: &Header) -> Result<(), Field> {
    require(
        (header.allocation == 0) == (header.flags != 0),
        Field::Allocation,
    )
}

/// Whether every set bit of an ACK's receipt `mask` names a fragment below `bound`, the count for GET and the grant for PUT: bit `i` names fragment `base + 1 + i`.
#[inline(always)]
fn mask_within(mask: u64, base: u32, bound: u32) -> bool {
    let room = u64::from(bound).saturating_sub(u64::from(base) + 1);
    room >= u64::BITS as u64 || mask >> room == 0
}

/// The object, length, fragment and offset fields all zero.
#[inline(always)]
fn no_object(header: &Header) -> Result<(), Field> {
    zeros(&[(Field::Allocation, header.allocation)])?;
    no_shape(header)
}

/// The length, fragment and offset fields all zero; the allocation field is free.
#[inline(always)]
fn no_shape(header: &Header) -> Result<(), Field> {
    zeros(&[
        (Field::Total, header.total),
        (Field::MetadataLen, u64::from(header.metadata_len)),
        (Field::BodyLen, u64::from(header.body_len)),
        (Field::Index, u64::from(header.index)),
        (Field::Count, u64::from(header.count)),
        (Field::Offset, header.offset),
    ])
}

/// The total is the two lengths' sum and the count is its fragment count.
#[inline(always)]
fn manifest(header: &Header) -> Result<(), Field> {
    lengths(header)?;
    let count = FragmentGeometry::fragments(header.total);
    require(u64::from(header.count) == count, Field::Count)
}

#[inline(always)]
fn lengths(header: &Header) -> Result<(), Field> {
    let total = u64::from(header.metadata_len) + u64::from(header.body_len);
    require(header.total == total, Field::Total)
}

/// Names the first field of a PUT DATA header that [`put_fragment`] refuses.
#[inline(always)]
fn put_fragment_fields(header: &Header) -> Result<(), Field> {
    let (first, start) = put_placed(header.offset).ok_or(Field::Offset)?;
    let count = FragmentGeometry::cut_fragments(first, header.total);
    require(u64::from(header.count) == count, Field::Count)?;
    require(header.index < header.count, Field::Index)?;
    let range = FragmentGeometry::cut_fragment(first, header.index, header.total);
    require(start == range.start, Field::Offset)?;
    let len = range.end - range.start;
    require(u64::from(header.datagram_len) == len, Field::DatagramLen)
}

/// A DATA fragment's index, offset and length match the manifest: offset `index * 8192`, 8192 bytes except the last, which carries the exact remainder.
#[inline(always)]
fn fragment(header: &Header) -> Result<(), Field> {
    if header.kind == Kind::Data && header.index | header.count == 0 {
        require(header.offset == 0, Field::Offset)?;
        return require(header.datagram_len == 0, Field::DatagramLen);
    }
    require(header.index < header.count, Field::Index)?;
    let range = FragmentGeometry::fragment(header.index, header.total);
    require(header.offset == range.start, Field::Offset)?;
    let len = range.end - range.start;
    require(u64::from(header.datagram_len) == len, Field::DatagramLen)
}

impl<'b> Frame<'b> {
    #[inline(always)]
    pub fn header(&self) -> Header {
        decode(self.kind, self.head)
    }

    #[inline(always)]
    pub(super) fn kind(&self) -> Kind {
        self.kind
    }

    #[inline(always)]
    pub(super) fn sequence(&self) -> u64 {
        be64(self.head, SEQUENCE_AT)
    }

    /// The datagram's body; its crc is unchecked until [`check_body`](Self::check_body) passes.
    #[inline]
    pub fn raw_body(&self) -> &'b [u8] {
        // `parse` builds a frame only from a datagram that holds its frame's lead.
        &self.rest[lead_len(self.kind, self.head)..]
    }

    /// A PUT DATA frame's header tag, the [`HEADER_TAG_LEN`] bytes between its header and its body; `None` for every other kind.
    #[inline]
    pub fn header_tag(&self) -> Option<[u8; HEADER_TAG_LEN]> {
        if self.kind != Kind::PutData {
            return None;
        }
        self.rest.first_chunk().copied()
    }

    /// The header's 192 bytes as the datagram carries them.
    #[inline]
    pub(super) fn encoded(&self) -> &'b [u8; HEADER_LEN] {
        self.head
    }

    /// [`parse`] admits HELLO, CHALLENGE and CONFIRM only with exactly [`BOOTSTRAP_BODY_LEN`] body bytes, and READY only with its longer body, which starts with the same caps.
    ///
    /// # Panics
    ///
    /// - If the body holds fewer than [`BOOTSTRAP_BODY_LEN`] bytes, which [`parse`] rules out for every bootstrap kind.
    #[inline]
    pub(super) fn bootstrap_body(&self) -> [u8; BOOTSTRAP_BODY_LEN] {
        *self
            .rest
            .first_chunk()
            .expect("a bootstrap kind's body holds its caps")
    }

    /// The MAC input for `endpoint` and `direction`, with the frame's whole body as the covered body. `None` for DATA and PUT DATA, whose covered body is the universal hash of the frame's body under its session's data key; [`KeyRing::authenticate`](super::KeyRing::authenticate) builds that input.
    pub fn mac_input(&self, endpoint: u32, direction: Direction) -> Option<MacInput<'b>> {
        if digest_direction(self.kind as u8).is_some() {
            return None;
        }
        Some(MacInput {
            endpoint,
            direction,
            header: self.authenticated(),
            body: [self.rest, &[]],
        })
    }

    /// The header's first 176 bytes, the part every tag covers.
    #[inline]
    pub fn authenticated(&self) -> &'b [u8; AUTHENTICATED_LEN] {
        let (authenticated, _) = self.head.split_first_chunk().expect("176 of 192 bytes");
        authenticated
    }

    /// The body crc the datagram carries, which [`check_body`](Self::check_body) verifies against the body.
    #[inline]
    pub fn body_crc(&self) -> u32 {
        be32(self.head, BODY_CRC_AT)
    }

    /// Checks the body crc over exactly the declared body bytes and returns them.
    ///
    /// # Errors
    ///
    /// `BodyCrc` when the stored crc differs.
    #[inline]
    pub fn check_body(&self, crc: Crc32c) -> Result<&'b [u8], FrameError> {
        let stored = self.body_crc();
        let body = self.raw_body();
        let computed = body_crc(crc, [body]);
        if computed != stored {
            return Err(FrameError::BodyCrc { stored, computed });
        }
        Ok(body)
    }
}

/// The inputs to a frame's tag: the owner endpoint, the direction, the header's first 176 bytes and the covered body, which is the concatenation of `body`'s slices. [`suffix`](Self::suffix) selects the MAC input layout.
#[derive(Debug, Clone, Copy)]
pub struct MacInput<'b> {
    /// The owner endpoint identifier, the first four bytes of the domain block big-endian.
    pub endpoint: u32,
    pub direction: Direction,
    pub header: &'b [u8; AUTHENTICATED_LEN],
    /// The covered body in at most two borrowed slices: the whole body of a frame other than DATA and PUT DATA, and the 16-byte body digest of either of those.
    pub body: [&'b [u8]; MAX_PAYLOAD_SLICES],
}

impl<'b> MacInput<'b> {
    /// Bytes of the covered body.
    pub fn body_len(&self) -> usize {
        self.body[0].len() + self.body[1].len()
    }

    /// The MAC domain block: the owner endpoint identifier big-endian, the direction byte, the peer session epoch from header bytes `[168, 176)`, then three zero bytes.
    #[inline(always)]
    pub fn domain(&self) -> [u8; 16] {
        let mut block = [0; 16];
        block[..4].copy_from_slice(&self.endpoint.to_be_bytes());
        block[4] = self.direction as u8;
        block[5..13].copy_from_slice(&self.header[EPOCH_AT..EPOCH_AT + 8]);
        block
    }

    #[inline(always)]
    pub(super) fn suffix(&self) -> Suffix {
        let [first, second] = self.body;
        if digest_direction(self.header[KIND_AT]).is_some() {
            return match <&[u8; DATA_DIGEST_LEN]>::try_from(first) {
                Ok(digest) if second.is_empty() => Suffix::Digest(*digest),
                _ if self.body_len() == DATA_DIGEST_LEN => {
                    let mut digest = [0; DATA_DIGEST_LEN];
                    digest[..first.len()].copy_from_slice(first);
                    digest[first.len()..].copy_from_slice(second);
                    Suffix::Digest(digest)
                }
                _ => Suffix::Body,
            };
        }
        if first.is_empty() && second.is_empty() {
            Suffix::Header
        } else {
            Suffix::Body
        }
    }
}

/// The MAC input bytes after header bytes `[0, 112)`.
#[derive(Clone, Copy)]
pub(super) enum Suffix {
    /// For a kind byte other than DATA's and PUT DATA's, when both body slices are empty, the suffix contains header bytes `[112, 160)`, then the body CRC `[164, 168)`.
    Header,
    Digest([u8; DATA_DIGEST_LEN]),
    /// For every other input, the suffix contains header bytes `[112, 176)`, then both body slices.
    Body,
}

fn pair(first: [u8; 4], second: [u8; 4]) -> [u8; 8] {
    let mut word = [0; 8];
    word[..4].copy_from_slice(&first);
    word[4..].copy_from_slice(&second);
    word
}

fn pair16(first: [u8; 2], second: [u8; 2]) -> [u8; 4] {
    [first[0], first[1], second[0], second[1]]
}

fn half(bytes: [u8; 16], at: usize) -> [u8; 8] {
    let mut word = [0; 8];
    word.copy_from_slice(&bytes[at..at + 8]);
    word
}

/// Encodes `header` with body `payload` into `out`, folding the body crc over the slices as they lie and the header crc over the encoded header.
/// `header.datagram_len` must equal the slices' total length, and a bootstrap or ownership kind's body must be the first slice; the tag is written as `header.tag`.
///
/// # Errors
///
/// Before any byte of `out` is written: a `DatagramLen` mismatch with the slices, a `Field { field: DatagramLen }` error when a bootstrap or ownership frame's second slice is nonempty, or the field constraint of the kind that [`parse`] would report.
///
/// It stays out of line and leaves by a tail call on every path, so it saves no register and its caller holds no state of the dispatch across the call.
#[inline(never)]
pub fn encode(
    crc: Crc32c,
    header: &Header,
    payload: [&[u8]; MAX_PAYLOAD_SLICES],
    out: &mut [u8; HEADER_LEN],
) -> Result<(), FrameError> {
    #[cfg(target_arch = "aarch64")]
    if crc.folds_lanes() {
        if header.datagram_len == 0 && payload[0].is_empty() && payload[1].is_empty() {
            // A frame that declares no body byte and carries none has the empty message's body crc and no slice to fold. The declared length is tested first, so a frame with a body leaves on that one test.
            carried(header, payload)?;
            // SAFETY: the mechanism folds lanes only after detection confirmed the CRC and AES extensions on this CPU.
            return unsafe { encode_bare(header, out, crc.start().finish()) };
        }
        // SAFETY: the mechanism folds lanes only after detection confirmed the CRC and AES extensions on this CPU.
        return unsafe { encode_walked(header, payload, out, (crc,)) };
    }
    encode_slices(header, payload, out, (crc,))
}

/// [`encode`] for a frame that declares or carries a body byte, under a mechanism that folds lanes: the body crc over the slices, then the lane encoder by a tail call.
///
/// Like [`encode_slices`], it is out of line, so `encode` needs no frame for it. Both take the crc last and in a one-field tuple, for the aarch64 release code of `encode` and of its callers.
///
/// `encode` receives its return slot in `x8` and its arguments in `x0` to `x3`; each of the two receives its return slot in `x0` and its arguments from `x1`. With the crc last, `encode` prepares either tail call with `mov x4, x0` and `mov x0, x8`: the crc's address moves to the last argument register, the return slot to the first, and `header`, `payload` and `out` stay in `x1` to `x3`.
///
/// `encode` copies its crc argument into the tuple and otherwise only reads it. A caller that holds the crc in a field or a local then passes the address of that field or local, and `encode` reads the crc there.
#[cfg(target_arch = "aarch64")]
#[inline(never)]
#[target_feature(enable = "crc,aes")]
fn encode_walked(
    header: &Header,
    payload: [&[u8]; MAX_PAYLOAD_SLICES],
    out: &mut [u8; HEADER_LEN],
    (crc,): (Crc32c,),
) -> Result<(), FrameError> {
    // Each slice is read from `payload` when its turn comes, so the second is not held across the first's fold.
    let [first, second] = &payload;
    let mut body = crc.start();
    if !first.is_empty() {
        body.update(first);
    }
    if !second.is_empty() {
        body.update(second);
    }
    encode_folded(header, payload, body.finish(), out)
}

/// [`encode`] under a mechanism that does not fold lanes: the body crc over the slices, then the checks of [`admitted`], and the stores and the mechanism's fold of [`encode_header`].
#[inline(never)]
fn encode_slices(
    header: &Header,
    payload: [&[u8]; MAX_PAYLOAD_SLICES],
    out: &mut [u8; HEADER_LEN],
    (crc,): (Crc32c,),
) -> Result<(), FrameError> {
    let body_crc = body_crc(crc, payload);
    match admitted(header, payload) {
        Ok(()) => {
            encode_header(header, body_crc, out, |words| crc.checksum_words(words));
            Ok(())
        }
        Err(refusal) => Err(refusal),
    }
}

/// The header crc folded as lanes over the words [`encode_header`] wrote. The lane encoders pass this one closure, so they instantiate `encode_header` for one fold.
#[cfg(target_arch = "aarch64")]
#[inline]
#[target_feature(enable = "crc,aes")]
fn lane_fold() -> impl FnOnce(&[[u8; 8]; AUTHENTICATED_LEN / 8]) -> u32 {
    |words| {
        Crc32c::checksum_written::<{ AUTHENTICATED_LEN / 8 }, { AUTHENTICATED_LEN / 8 }>(words, 0)
    }
}

/// The lane encoder for a frame that declares no body byte and carries none, whose empty payload [`carried`] accepted. A header [`encodable`] accepts leaves by a tail call to [`write_folded`] and any other header by one to [`fold_ordered`], so this function makes no call it returns from and saves no register.
#[cfg(target_arch = "aarch64")]
#[inline(never)]
#[target_feature(enable = "crc,aes")]
fn encode_bare(
    header: &Header,
    out: &mut [u8; HEADER_LEN],
    body_crc: u32,
) -> Result<(), FrameError> {
    if encodable(header, &[]) {
        return write_folded(header, out, body_crc);
    }
    fold_ordered(header, out, body_crc)
}

/// The lane encoder for a frame with no body byte whose header [`encode_bare`] did not accept: [`ordered`] accepts it or names the failure before any byte of `out` is written.
#[cfg(target_arch = "aarch64")]
#[inline(never)]
#[target_feature(enable = "crc,aes")]
fn fold_ordered(
    header: &Header,
    out: &mut [u8; HEADER_LEN],
    body_crc: u32,
) -> Result<(), FrameError> {
    ordered(header, &[])?;
    write_folded(header, out, body_crc)
}

/// The stores and the lane fold of [`encode_header`] for a frame with no body byte that the checks accepted. It makes no call, and both paths of [`encode_bare`] end in this one copy.
#[cfg(target_arch = "aarch64")]
#[inline(never)]
#[target_feature(enable = "crc,aes")]
fn write_folded(
    header: &Header,
    out: &mut [u8; HEADER_LEN],
    body_crc: u32,
) -> Result<(), FrameError> {
    encode_header(header, body_crc, out, lane_fold());
    Ok(())
}

/// Accepts `payload` as the body `header` declares: the slices' total length is `header.datagram_len`, and a bootstrap or ownership kind's body is the first slice alone. Otherwise the first of [`encode`]'s two payload errors.
#[inline(always)]
fn carried(header: &Header, payload: [&[u8]; MAX_PAYLOAD_SLICES]) -> Result<(), FrameError> {
    let received: usize = payload.iter().map(|slice| slice.len()).sum();
    if header.datagram_len as usize != received {
        return Err(FrameError::DatagramLen {
            declared: header.datagram_len,
            received,
        });
    }
    // A control body travels as one slice, the one the MAC input covers.
    if (header.kind.is_bootstrap() || header.kind.is_ownership()) && !payload[1].is_empty() {
        return Err(bad(header.kind, Field::DatagramLen));
    }
    Ok(())
}

/// [`encode`] with the body crc `body_crc` the caller computed over the slices' bytes, which a sender holding its payload's verified checksums supplies without folding the payload again.
#[inline]
pub fn encode_with_body_crc(
    crc: Crc32c,
    header: &Header,
    payload: [&[u8]; MAX_PAYLOAD_SLICES],
    body_crc: u32,
    out: &mut [u8; HEADER_LEN],
) -> Result<(), FrameError> {
    #[cfg(target_arch = "aarch64")]
    if crc.folds_lanes() {
        // SAFETY: the mechanism folds lanes only after detection confirmed the CRC and AES extensions on this CPU.
        return unsafe { encode_folded(header, payload, body_crc, out) };
    }
    match admitted(header, payload) {
        Ok(()) => {
            encode_header(header, body_crc, out, |words| crc.checksum_words(words));
            Ok(())
        }
        Err(refusal) => Err(refusal),
    }
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "crc,aes")]
fn encode_folded(
    header: &Header,
    payload: [&[u8]; MAX_PAYLOAD_SLICES],
    body_crc: u32,
    out: &mut [u8; HEADER_LEN],
) -> Result<(), FrameError> {
    match admitted(header, payload) {
        Ok(()) => {
            encode_header(header, body_crc, out, lane_fold());
            Ok(())
        }
        Err(refusal) => Err(refusal),
    }
}

/// Accepts `header` with the body `payload` for [`encode_header`]: `payload` by [`carried`], then the header by [`encodable`] or [`ordered`]. The caller asks it before any byte of its output is written.
///
/// [`carried`]'s refusal here and this function's refusal in each caller return as they are, by a `match`: `?` in those places passes the refusal through `From`, which adds instructions to the encoders' path for an accepted frame with a body. [`ordered`]'s refusal returns by `?`, the shorter form on that path.
#[inline(always)]
fn admitted(header: &Header, payload: [&[u8]; MAX_PAYLOAD_SLICES]) -> Result<(), FrameError> {
    match carried(header, payload) {
        Ok(()) => {}
        Err(refusal) => return Err(refusal),
    }
    if !encodable(header, payload[0]) {
        ordered(header, payload[0])?;
    }
    Ok(())
}

/// Writes `header` into `out`, with `body_crc` in its field and the header crc `fold` computes over the authenticated bytes. The caller has accepted the header and its body, by [`admitted`] or by [`encode_bare`]'s checks.
#[inline(always)]
fn encode_header(
    header: &Header,
    body_crc: u32,
    out: &mut [u8; HEADER_LEN],
    fold: impl FnOnce(&[[u8; 8]; AUTHENTICATED_LEN / 8]) -> u32,
) {
    // Every header word is written whole: each eight-byte load of the checksum then reads one store.
    let mut put = |at: usize, word: [u8; 8]| out[at..at + 8].copy_from_slice(&word);
    put(0, MAGIC);
    put(
        VERSION_AT,
        pair(
            pair16(VERSION.to_be_bytes(), [header.kind as u8, header.flags]),
            pair16(
                (HEADER_LEN as u16).to_be_bytes(),
                header.cut_ahead.to_be_bytes(),
            ),
        ),
    );
    put(
        PRINCIPAL_AT,
        pair(
            header.principal.to_be_bytes(),
            header.key_epoch.to_be_bytes(),
        ),
    );
    put(OWNER_NONCE_AT, half(header.owner_nonce, 0));
    put(OWNER_NONCE_AT + 8, half(header.owner_nonce, 8));
    put(CLIENT_NONCE_AT, half(header.client_nonce, 0));
    put(CLIENT_NONCE_AT + 8, half(header.client_nonce, 8));
    put(REQUEST_AT, header.request.to_be_bytes());
    put(SEQUENCE_AT, header.sequence.to_be_bytes());
    put(ALLOCATION_AT, header.allocation.to_be_bytes());
    put(TOTAL_AT, header.total.to_be_bytes());
    put(
        METADATA_AT,
        pair(
            header.metadata_len.to_be_bytes(),
            header.body_len.to_be_bytes(),
        ),
    );
    put(
        INDEX_AT,
        pair(header.index.to_be_bytes(), header.count.to_be_bytes()),
    );
    put(OFFSET_AT, header.offset.to_be_bytes());
    put(
        DATAGRAM_AT,
        pair(
            header.datagram_len.to_be_bytes(),
            header.grant.to_be_bytes(),
        ),
    );
    put(
        STATUS_AT,
        pair(
            pair16(header.status.to_be_bytes(), header.put_ahead.to_be_bytes()),
            header.remaining_ms.to_be_bytes(),
        ),
    );
    for (at, word) in header.key.as_chunks::<8>().0.iter().enumerate() {
        put(KEY_AT + 8 * at, *word);
    }
    // The header crc field holds zeros until the fold over the authenticated bytes fills it.
    put(HEADER_CRC_AT, pair([0; 4], body_crc.to_be_bytes()));
    put(EPOCH_AT, header.epoch.to_be_bytes());
    put(TAG_AT, half(header.tag, 0));
    put(TAG_AT + 8, half(header.tag, 8));
    let crc = fold(words(&out[..AUTHENTICATED_LEN]));
    out[HEADER_CRC_AT..HEADER_CRC_AT + 4].copy_from_slice(&crc.to_be_bytes());
}

/// What a DATA frame inside a body's run has of its own; every other field of its header is that of the run's [`Leader`].
#[derive(Clone, Copy)]
pub(super) struct InRun {
    pub(super) sequence: u64,
    pub(super) index: u32,
    pub(super) offset: u64,
    pub(super) datagram_len: u32,
    pub(super) body_crc: u32,
}

/// The first frame of a body's run, encoded and untagged, from which the frames behind it are written.
pub(super) struct Leader<'h> {
    encoded: &'h [u8; HEADER_LEN],
    #[cfg(target_arch = "aarch64")]
    own: InRun,
}

impl<'h> Leader<'h> {
    pub(super) fn of(encoded: &'h [u8; HEADER_LEN]) -> Self {
        Self {
            encoded,
            #[cfg(target_arch = "aarch64")]
            own: InRun {
                sequence: be64(encoded, SEQUENCE_AT),
                index: be32(encoded, INDEX_AT),
                offset: be64(encoded, OFFSET_AT),
                datagram_len: be32(encoded, DATAGRAM_AT),
                body_crc: be32(encoded, BODY_CRC_AT),
            },
        }
    }

    /// Encodes the run's frame `own` into `out`, whose bytes are then those of [`encode_with_body_crc`] for its whole header.
    #[inline]
    pub(super) fn encode_behind(&self, crc: Crc32c, own: &InRun, out: &mut [u8; HEADER_LEN]) {
        *out = *self.encoded;
        let mut put = |at: usize, word: [u8; 8]| out[at..at + 8].copy_from_slice(&word);
        put(SEQUENCE_AT, own.sequence.to_be_bytes());
        put(
            INDEX_AT,
            pair(
                own.index.to_be_bytes(),
                be32(self.encoded, COUNT_AT).to_be_bytes(),
            ),
        );
        put(OFFSET_AT, own.offset.to_be_bytes());
        put(DATAGRAM_AT, pair(own.datagram_len.to_be_bytes(), [0; 4]));
        put(HEADER_CRC_AT, pair([0; 4], own.body_crc.to_be_bytes()));
        #[cfg(target_arch = "aarch64")]
        let checksum = if crc.folds_lanes() {
            // SAFETY: the mechanism folds lanes only after detection confirmed the CRC and AES extensions on this CPU.
            unsafe { self.checksum_behind(own) }
        } else {
            crc.checksum_words(words::<{ AUTHENTICATED_LEN / 8 }>(
                &out[..AUTHENTICATED_LEN],
            ))
        };
        #[cfg(not(target_arch = "aarch64"))]
        let checksum = crc.checksum_words(words::<{ AUTHENTICATED_LEN / 8 }>(
            &out[..AUTHENTICATED_LEN],
        ));
        out[HEADER_CRC_AT..HEADER_CRC_AT + 4].copy_from_slice(&checksum.to_be_bytes());
    }

    /// The header crc of the run's frame `own`, from the leader's and the fields in which the two differ, so that no word just written is read back.
    #[cfg(target_arch = "aarch64")]
    #[inline]
    #[target_feature(enable = "crc,aes")]
    fn checksum_behind(&self, own: &InRun) -> u32 {
        const LAST: usize = AUTHENTICATED_LEN / 16 - 1;
        const { assert!(AUTHENTICATED_LEN.is_multiple_of(16) && HEADER_CRC_AT / 16 == LAST) };
        const {
            assert!(
                SEQUENCE_AT.is_multiple_of(16)
                    && INDEX_AT.is_multiple_of(16)
                    && OFFSET_AT == INDEX_AT + 8
            )
        };
        const { assert!(DATAGRAM_AT.is_multiple_of(16) && BODY_CRC_AT == HEADER_CRC_AT + 4) };
        let first = &self.own;
        // A field of four bytes at an even word's start fills the low half of the word as memory holds it.
        let half = |a: u32, b: u32| u64::from((a ^ b).swap_bytes());
        let sequence = (own.sequence ^ first.sequence).swap_bytes();
        let offset = (own.offset ^ first.offset).swap_bytes();
        let changes = [
            (LAST - SEQUENCE_AT / 16, [sequence, 0]),
            (LAST - INDEX_AT / 16, [half(own.index, first.index), offset]),
            (
                LAST - DATAGRAM_AT / 16,
                [half(own.datagram_len, first.datagram_len), 0],
            ),
            (0, [half(own.body_crc, first.body_crc) << 32, 0]),
        ];
        Crc32c::checksum_changed(be32(self.encoded, HEADER_CRC_AT), changes)
    }
}

/// The MAC input for the encoded header uses the `payload` slices passed to [`encode`] as its covered body.
///
/// `None` when the version is not [`VERSION`], the kind is unlisted or is DATA or PUT DATA, whose covered body is the universal hash of the frame's body under its session's data key and whose input [`KeyRing`](super::KeyRing) builds, or when the payload's length differs from the header's datagram body length.
#[inline]
pub fn mac_input_for<'b>(
    encoded: &'b [u8; HEADER_LEN],
    payload: [&'b [u8]; MAX_PAYLOAD_SLICES],
    endpoint: u32,
    direction: Direction,
) -> Option<MacInput<'b>> {
    Kind::from_wire(encoded[KIND_AT]).filter(|&kind| digest_direction(kind as u8).is_none())?;
    let declared = usize::try_from(be32(encoded, DATAGRAM_AT)).ok()?;
    if be16(encoded, VERSION_AT) != VERSION || payload[0].len() + payload[1].len() != declared {
        return None;
    }
    Some(MacInput {
        endpoint,
        direction,
        header: encoded.first_chunk()?,
        body: payload,
    })
}

/// The owner and client boot nonces of an encoded DATA header whose datagram body length is `payload_len`, naming the session whose data key digests its body; `None` for any other length.
#[inline]
pub(super) fn data_session(
    encoded: &[u8; HEADER_LEN],
    payload_len: usize,
) -> Option<([u8; 16], [u8; 16])> {
    if usize::try_from(be32(encoded, DATAGRAM_AT)).ok()? != payload_len {
        return None;
    }
    let nonce = |at: usize| {
        let mut nonce = [0; 16];
        nonce.copy_from_slice(&encoded[at..at + 16]);
        nonce
    };
    Some((nonce(OWNER_NONCE_AT), nonce(CLIENT_NONCE_AT)))
}

/// The MAC input of a DATA frame whose first 176 header bytes are `header`, with `digest` as the covered body: the 16-byte universal hash of the frame's body under its session's data key.
pub(super) fn data_mac_input<'b>(
    header: &'b [u8; AUTHENTICATED_LEN],
    digest: &'b [u8; DATA_DIGEST_LEN],
    endpoint: u32,
    direction: Direction,
) -> MacInput<'b> {
    MacInput {
        endpoint,
        direction,
        header,
        body: [digest, &[]],
    }
}

/// Bytes of a DATA frame's body digest, the covered body of its MAC input.
pub const DATA_DIGEST_LEN: usize = 16;

/// The value of byte 13 of a header tag's domain block. Every other MAC input's domain block holds zero in byte 13.
pub const HEADER_TAG_LABEL: u8 = b'H';

/// A header tag's MAC input contains a 16-byte domain block followed by 100 header bytes selected by [`HeaderTagInput::blocks`].
pub const HEADER_TAG_INPUT_LEN: usize = 116;

/// A PUT DATA frame's header tag binds the owner endpoint and direction to selected header bytes, including the frame tag in bytes `[176, 192)`.
#[derive(Debug, Clone, Copy)]
pub struct HeaderTagInput<'b> {
    pub endpoint: u32,
    pub direction: Direction,
    pub header: &'b [u8; HEADER_LEN],
}

impl HeaderTagInput<'_> {
    /// The header tag's domain block encodes the owner endpoint, direction and peer session epoch, with [`HEADER_TAG_LABEL`] in byte 13.
    #[inline(always)]
    pub fn domain(&self) -> [u8; 16] {
        let epoch = u64::from_le_bytes(array(self.header, EPOCH_AT));
        let start = u64::from(self.endpoint.swap_bytes()) | (self.direction as u64) << 32;
        let low = start | epoch << 40;
        let high = epoch >> 24 | u64::from(HEADER_TAG_LABEL) << 40;
        (u128::from(high) << 64 | u128::from(low)).to_le_bytes()
    }

    /// Whether `first` is the first block of [`blocks`](Self::blocks), compared with the header where it lies.
    #[inline(always)]
    pub(super) fn starts_as(&self, first: &[u8; 64]) -> bool {
        let word = |at: usize| u128::from_ne_bytes(array(first, at));
        let header = |at: usize| u128::from_ne_bytes(array(self.header, VERSION_AT + at));
        let domain = u128::from_ne_bytes(self.domain());
        (word(0) == domain)
            & (word(16) == header(0))
            & (word(32) == header(16))
            & (word(48) == header(32))
    }

    /// The first MAC input block holds the domain block followed by header bytes `[8, 56)`. The second concatenates header bytes `[56, 72)`, `[88, 96)`, `[104, 112)`, `[164, 168)` and `[176, 192)`.
    #[inline(always)]
    pub fn blocks(&self) -> ([u8; 64], [u8; HEADER_TAG_INPUT_LEN - 64]) {
        let header = self.header;
        let mut first = [0; 64];
        first[..16].copy_from_slice(&self.domain());
        first[16..].copy_from_slice(&header[VERSION_AT..REQUEST_AT]);
        let mut last = [0; HEADER_TAG_INPUT_LEN - 64];
        last[..16].copy_from_slice(&header[REQUEST_AT..ALLOCATION_AT]);
        last[16..24].copy_from_slice(&header[METADATA_AT..INDEX_AT]);
        last[24..32].copy_from_slice(&header[OFFSET_AT..DATAGRAM_AT]);
        last[32..36].copy_from_slice(&header[BODY_CRC_AT..EPOCH_AT]);
        last[36..].copy_from_slice(&header[TAG_AT..]);
        (first, last)
    }
}

const _: () = assert!(
    REQUEST_AT - VERSION_AT == 48
        && ALLOCATION_AT - REQUEST_AT == 16
        && INDEX_AT - METADATA_AT == 8
        && DATAGRAM_AT - OFFSET_AT == 8
        && EPOCH_AT - BODY_CRC_AT == 4
        && HEADER_LEN - TAG_AT == 16
);

/// Writes `tag` into an encoded header; the header crc excludes the tag, so the header stays canonical.
#[inline]
pub fn seal(encoded: &mut [u8; HEADER_LEN], tag: [u8; 16]) {
    encoded[TAG_AT..].copy_from_slice(&tag);
}

const _: () = assert!(FRAGMENT_LEN == 8192 && TAG_AT + 16 == HEADER_LEN);

// A frame is its kind, a header pointer and a body slice.
const _: () = assert!(size_of::<Frame<'_>>() == 32);

// The fields [`encode`] packs into shared words sit side by side.
const _: () = assert!(
    KIND_AT == VERSION_AT + 2
        && FLAGS_AT == KIND_AT + 1
        && HEADER_LEN_AT == FLAGS_AT + 1
        && RESERVED_AT == HEADER_LEN_AT + 2
        && KEY_EPOCH_AT == PRINCIPAL_AT + 4
        && BODY_AT == METADATA_AT + 4
        && COUNT_AT == INDEX_AT + 4
        && GRANT_AT == DATAGRAM_AT + 4
        && STATUS_RESERVED_AT == STATUS_AT + 2
        && REMAINING_AT == STATUS_RESERVED_AT + 2
        && BODY_CRC_AT == HEADER_CRC_AT + 4
);

#[cfg(test)]
pub(super) mod tests;
