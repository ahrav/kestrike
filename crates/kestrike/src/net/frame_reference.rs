//! The reference decoder implements the fixed-field contract from `net/frame.rs` with independent offsets, constants, and bitwise crc32c, and the two frames of a GET's hit as wire version 5 states them.
//!
//! [`decode`] follows the first invariant's check order and returns the [`Refusal`] for the first failure:
//!
//! 1. The truncation flag is clear (first invariant).
//! 2. At least 192 bytes arrived (first invariant).
//! 3. The magic at bytes `[0, 8)` is `IMGNET01` (layout paragraph).
//! 4. The header length, the `u16` at 12, is 192 (layout paragraph).
//! 5. The version, the `u16` at 8, is [`VERSION`] (layout paragraph).
//! 6. The kind, the byte at 10, is 1 to 5, 7, 8 or 10 to 29: version 5 lists no kind 6 and no kind 9 (sixth invariant's kind ranges).
//! 7. The flags, the byte at 11, are 0, or 1 for kinds 14, 15 and 16 (layout paragraph).
//! 8. Kind 4 stores `cut_ahead` and `put_ahead` as `u16` values at byte offsets 14 and 122, respectively. All other kinds require both fields to be zero.
//! 9. The datagram body length, the `u32` at 112, equals the byte count from offset 192 on, or for kind 16 from offset 208 plus the pad on (first invariant and layout paragraph). A kind 16 frame carries a pad when the low 48 bits of the `u64` at 104 are zero, the count, the `u32` at 100, is 2 or more and the high 16 bits of the `u64` at 104 are below 8192: the pad is as long as those 16 bits say.
//! 10. A DATA frame, kind 7, and an ACK, kind 8, have a shape [`hit`] reads.
//! 11. The header crc, the `u32` at 160, equals the crc32c of `[0, 176)` with `[160, 164)` read as zero (first invariant).
//!
//! A successful [`decode`] establishes fixed-field validity and, for DATA and ACK, the shape of a hit's frame. The frame contract has the production decoder check every field constraint of the kind, the client boot nonce's nonzero rule among them, after the datagram length and before the header crc; [`decode`]'s checks end at the eleven above.
//!
//! A hit in version 5 is the DATA frames of one object and the ACKs that answer them. Each DATA header carries the object's manifest at bytes `[72, 104)`: the allocation, the total, the metadata length, the body length and, behind the fragment's index, the fragment count. The total is the sum of the two lengths, and the count is the number of 8,192-byte fragments the total fills, the last one shorter where the total is no multiple. Fragment `i` holds the object's bytes from `i * 8192` to the lesser of `(i + 1) * 8192` and the total, so each DATA frame names the whole manifest and its own place in it, whatever its index. An object of no bytes has a count of 0, and its one DATA frame carries index 0 and no body. An ACK carries the manifest, the receipt base in the index field and the receipt mask in the offset field: its sender holds every fragment below the base, and bit `i` of the mask names fragment `base + 1 + i`, below the count. The ACK whose base equals the count is the receipt that ends the hit; for an object of no bytes it is base 0 of count 0.
//!
//! The crc is crc32c, the Castagnoli crc: reflected polynomial `0x82F63B78`, with the initial value and the final xor all ones.
//!
//! A source-text test rejects both the parent-module path keyword and the library-root path keyword, even in comments. In code, the test also rejects macro definitions, inclusion macros, `path` attributes, and out-of-line module declarations.

/// The wire version a frame carries in the `u16` at 8. Every version byte this decoder reads is held to this constant.
pub const VERSION: u16 = 5;

/// The offset of the body: a datagram's bytes from here on are its body, and the datagram body length counts them.
pub const BODY_START: usize = 192;

/// The length of each fragment ahead of an object's last, which holds the remainder.
const FRAGMENT: u64 = 8192;

/// For kind 16, the body length counts bytes from offset 208 plus the frame's pad onward. For every other kind, and for a datagram shorter than a header, it counts bytes from [`BODY_START`] onward.
pub fn body_start(bytes: &[u8]) -> usize {
    if bytes.len() < BODY_START || bytes[10] != 16 {
        return BODY_START;
    }
    let (short, start) = (be(bytes, 104, 2), be(bytes, 106, 6));
    let padded = start == 0 && be(bytes, 100, 4) >= 2 && short < FRAGMENT;
    BODY_START + 16 + if padded { short as usize } else { 0 }
}

/// The fields [`decode`] returns for a datagram that passes its checks: the kind byte, the variable header fields and the stored body crc. The body stays in the caller's slice. Multibyte integers are read big-endian, and `body_crc` is the stored value at offset 164, returned unchecked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fields {
    pub kind: u8,
    pub principal: u32,
    pub key_epoch: u32,
    pub owner_nonce: [u8; 16],
    pub client_nonce: [u8; 16],
    pub request: u64,
    pub sequence: u64,
    pub allocation: u64,
    pub total: u64,
    pub metadata_len: u32,
    pub body_len: u32,
    pub index: u32,
    pub count: u32,
    pub offset: u64,
    pub datagram_len: u32,
    pub grant: u32,
    pub status: u16,
    pub remaining_ms: u32,
    pub key: [u8; 32],
    pub epoch: u64,
    pub tag: [u8; 16],
    pub flags: u8,
    pub put_ahead: u16,
    pub cut_ahead: u16,
    pub body_crc: u32,
}

/// The check a datagram failed first. The variants follow the order in which [`decode`] applies the checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    Truncated,
    Short,
    Magic,
    HeaderLen,
    Version,
    Kind,
    Flags,
    Reserved,
    DatagramLen,
    /// A DATA frame or an ACK whose fields have no shape [`hit`] reads.
    Hit,
    HeaderCrc,
}

/// The object a frame of a hit names: its allocation, its total, its two lengths and its fragment count. A client binds the manifest of the first DATA frame it takes, and every later frame of the request names the same five values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Manifest {
    pub allocation: u64,
    pub total: u64,
    pub metadata_len: u32,
    pub body_len: u32,
    pub count: u32,
}

/// What a DATA frame or an ACK says in a GET's hit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    /// A DATA frame that holds fragment `index` of an object of one byte or more.
    Fragment { manifest: Manifest, index: u32 },
    /// The one DATA frame of an object of no bytes: index 0 of count 0, with no body.
    Empty { manifest: Manifest },
    /// An ACK whose sender holds every fragment below `base`. A `base` equal to the manifest's count is the receipt that ends the hit.
    Receipt { manifest: Manifest, base: u32 },
}

/// [`decode`] handles inputs of any length and reads at most the first 192 bytes. The caller supplies the transport's truncation flag as `truncated`.
///
/// # Errors
///
/// [`decode`] returns the [`Refusal`] for the first failing check.
pub fn decode(bytes: &[u8], truncated: bool) -> Result<Fields, Refusal> {
    if truncated {
        return Err(Refusal::Truncated);
    }
    if bytes.len() < BODY_START {
        return Err(Refusal::Short);
    }
    if bytes[..8] != *b"IMGNET01" {
        return Err(Refusal::Magic);
    }
    if be(bytes, 12, 2) != 192 {
        return Err(Refusal::HeaderLen);
    }
    if be(bytes, 8, 2) != VERSION as u64 {
        return Err(Refusal::Version);
    }
    if bytes[10] < 1 || bytes[10] > 29 || bytes[10] == 6 || bytes[10] == 9 {
        return Err(Refusal::Kind);
    }
    let flagged = bytes[10] == 14 || bytes[10] == 15 || bytes[10] == 16;
    if bytes[11] > 1 || (bytes[11] == 1 && !flagged) {
        return Err(Refusal::Flags);
    }
    if (be(bytes, 14, 2) != 0 || be(bytes, 122, 2) != 0) && bytes[10] != 4 {
        return Err(Refusal::Reserved);
    }
    if be(bytes, 112, 4) + (body_start(bytes) - BODY_START) as u64
        != (bytes.len() - BODY_START) as u64
    {
        return Err(Refusal::DatagramLen);
    }
    let fields = Fields {
        kind: bytes[10],
        principal: be(bytes, 16, 4) as u32,
        key_epoch: be(bytes, 20, 4) as u32,
        owner_nonce: array(bytes, 24),
        client_nonce: array(bytes, 40),
        request: be(bytes, 56, 8),
        sequence: be(bytes, 64, 8),
        allocation: be(bytes, 72, 8),
        total: be(bytes, 80, 8),
        metadata_len: be(bytes, 88, 4) as u32,
        body_len: be(bytes, 92, 4) as u32,
        index: be(bytes, 96, 4) as u32,
        count: be(bytes, 100, 4) as u32,
        offset: be(bytes, 104, 8),
        datagram_len: be(bytes, 112, 4) as u32,
        grant: be(bytes, 116, 4) as u32,
        status: be(bytes, 120, 2) as u16,
        remaining_ms: be(bytes, 124, 4) as u32,
        key: array(bytes, 128),
        epoch: be(bytes, 168, 8),
        tag: array(bytes, 176),
        flags: bytes[11],
        put_ahead: be(bytes, 122, 2) as u16,
        cut_ahead: be(bytes, 14, 2) as u16,
        body_crc: be(bytes, 164, 4) as u32,
    };
    if (fields.kind == 7 || fields.kind == 8) && hit(&fields).is_none() {
        return Err(Refusal::Hit);
    }
    if be(bytes, 160, 4) != header_crc(bytes) as u64 {
        return Err(Refusal::HeaderCrc);
    }
    Ok(fields)
}

/// Reads the fields of a DATA frame or an ACK as a frame of a hit. The result is `None` for any other kind, for a manifest whose total is no sum of its lengths or whose count is no fragment count of its total, and for an index, offset, body length or mask with no place in that manifest.
pub fn hit(fields: &Fields) -> Option<Hit> {
    let total = fields.metadata_len as u64 + fields.body_len as u64;
    if fields.total != total || fields.count as u64 != total.div_ceil(FRAGMENT) {
        return None;
    }
    let manifest = Manifest {
        allocation: fields.allocation,
        total,
        metadata_len: fields.metadata_len,
        body_len: fields.body_len,
        count: fields.count,
    };
    let (index, count) = (fields.index, fields.count);
    match fields.kind {
        7 if count == 0 => {
            let lone = index == 0 && fields.offset == 0 && fields.datagram_len == 0;
            lone.then_some(Hit::Empty { manifest })
        }
        7 => {
            let start = index as u64 * FRAGMENT;
            let len = total.checked_sub(start)?.min(FRAGMENT);
            let placed =
                index < count && fields.offset == start && fields.datagram_len as u64 == len;
            placed.then_some(Hit::Fragment { manifest, index })
        }
        8 => {
            // Bit `i` of the mask names fragment `index + 1 + i`, so the bits from `count - index - 1` up name none.
            let named = (count as u64).saturating_sub(index as u64 + 1);
            let within = named >= 64 || fields.offset >> named == 0;
            let receipt = index <= count && fields.datagram_len == 0 && within;
            receipt.then_some(Hit::Receipt {
                manifest,
                base: index,
            })
        }
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Begun {
    Held,
    Covered,
}

pub fn begun(fields: &Fields) -> Option<Begun> {
    match (fields.kind, fields.status) {
        (19, 29) => Some(Begun::Held),
        (19, 30) => Some(Begun::Covered),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Answer {
    pub version: u16,
    pub client_nonce: [u8; 16],
    pub request: u64,
}

pub fn answer(bytes: &[u8]) -> Option<Answer> {
    if bytes.len() != BODY_START || bytes[..8] != *b"IMGNET01" || be(bytes, 12, 2) != 192 {
        return None;
    }
    let zero = |from: usize, to: usize| bytes[from..to].iter().all(|byte| *byte == 0);
    if !(zero(10, 12) && zero(14, 40) && zero(64, 192)) {
        return None;
    }
    Some(Answer {
        version: be(bytes, 8, 2) as u16,
        client_nonce: array(bytes, 40),
        request: be(bytes, 56, 8),
    })
}

fn be(bytes: &[u8], at: usize, width: usize) -> u64 {
    let mut value = 0u64;
    for i in 0..width {
        value = (value << 8) | bytes[at + i] as u64;
    }
    value
}

fn array<const N: usize>(bytes: &[u8], at: usize) -> [u8; N] {
    let mut out = [0u8; N];
    out.copy_from_slice(&bytes[at..at + N]);
    out
}

fn header_crc(bytes: &[u8]) -> u32 {
    let mut header = [0u8; 176];
    header.copy_from_slice(&bytes[..176]);
    header[160..164].fill(0);
    bitwise_crc32c(&header)
}

/// Returns the crc32c of `bytes`, one bit at a time: reflected Castagnoli polynomial `0x82F63B78`, initial value and final xor all ones.
pub fn bitwise_crc32c(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    let mut at = 0;
    while at < bytes.len() {
        crc ^= bytes[at] as u32;
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0x82F6_3B78
            } else {
                crc >> 1
            };
        }
        at += 1;
    }
    !crc
}
