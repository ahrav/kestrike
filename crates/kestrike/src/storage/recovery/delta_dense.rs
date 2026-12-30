//! Dense delta records: a suffix record coded field by field against the record before it in its own block, with
//! the packer and the reader of the block payloads that hold such records.
//!
//! The module holds this layout's codec alone. The suffix log, the volume's delta writer and the warm load write
//! and read blocks through `delta`, whose [`Record`] every body here decodes to.
//!
//! Invariants owned by this module:
//!
//! - LOSSLESS: under the context [`encode`] met, [`decode`] returns the record `encode` was given, for every
//!   record whose entry passes [`shaped`], which are the records a writer frames.
//! - BLOCK-ALONE: a block's records of one part decode from the block's own bytes and its session. A [`Context`]
//!   starts at [`Context::of`] the block's session and a record whose one part lies in the block moves it. A
//!   record of several parts is coded against the context its first part met and leaves every block's context as
//!   it stood.
//! - FAILED-BODY-ENDS-BLOCK: a body that fails ends its block's reading. [`Reader::block`] gives `None` for that
//!   body and for each body behind it in the block, whose contexts rest on the failed one, and reads the next
//!   block from that block's own first context. Every body a writer codes decodes, so a block that passed its crc
//!   and holds a failing body is damage, as it is under `delta`, whose layout codes each body alone.
//! - ONE-CODE: under one context a record has one body. [`decode`] accepts a flag only where its stated value
//!   differs from the prediction, a written key only where it differs from the removed key, a varint only in its
//!   shortest form and a flags byte only with its reserved bits clear.
//!
//! Layout. A payload opens as `delta`'s does: `0..8` the first part's sequence, `8` the part count, `9` the block's
//! distance from the first LSN of its write command. A part is a head and a body. The head of a record's one part
//! is a little-endian word with the kind in bits 0 and 1, zero in bits 2 and 3 and the body's length in bits 4 to
//! 15; a part of a record of several sets bit 2 and adds its index and the record's part count, two bytes each. A
//! part takes its sequence from its place: a block's first part is of the payload's sequence and each later part
//! of the next one, as a log's records take dense sequences in append order (SEQ-IS-LINEARIZATION in `suffix`).
//!
//! A body is one or two halves, the removed one first. A removed half is `flags, key, slot, incarnation,
//! [session], [version]`, with the cause in bits 2 and 3 of its flags. An inserted half is `flags, [key], slot,
//! incarnation, [session], [version], [[lifetime], birth], [tail], [count], extents`. A number is an LEB128
//! varint, and a difference is the zigzag of `value - prediction`, wrapping. An extent is the varint of
//! `zigzag(start - prediction) << 4 | tail << 1 | other`, and where `other` is set its length in units follows as
//! one byte: a shaped entry's extent is direct, of at most 64 units.
//!
//! Predictions. An inserted session is the block's until an insert names another. A removed session is the last
//! removed one, the block's at first. The version, the slot and the incarnation are the last coded ones, zero at
//! first, where an allocation is `slot << 32 | incarnation`. A lifetime and a tail are the last coded ones, zero
//! at first. A birth, `deadline_ns - lifetime_ms * 1_000_000`, is the last coded one, zero at first. An extent's
//! start is the end of the extent coded before it, unit zero at first, and its length that extent's, one unit at
//! first.

use super::super::extent::{LOCATOR_LEN_LIMIT, LOCATOR_START_LIMIT};
use super::super::geometry::EXTENT_LIMIT;
use super::capture::CaptureEntry;
use super::delta::{Cause, Identity, Record, shaped};

pub(super) const INSERT: u8 = 1;
pub(super) const REMOVE: u8 = 2;
pub(super) const REPLACE: u8 = 3;

/// Flag of either half: the session differs from its prediction and its difference follows the incarnation.
const SESSION: u8 = 1;
/// Flag of either half: the version differs from its prediction and its difference follows the session's place.
const VERSION: u8 = 1 << 1;
/// Removed half: the cause lies in bits 2 and 3.
const CAUSE_SHIFT: u32 = 2;
/// Inserted half: the expiry pair is not `(0, 0)` and its birth follows.
const EXPIRES: u8 = 1 << 2;
/// Inserted half: the lifetime differs from its prediction and stands ahead of the birth.
const LIFETIME: u8 = 1 << 3;
/// Inserted half: the tail differs from its prediction and follows.
const TAIL: u8 = 1 << 4;
/// Inserted half: the entry holds another count of extents than one, and the count follows.
const COUNT: u8 = 1 << 5;
/// Inserted half of a REPLACE: the key is the removed half's and is not written.
const SAME_KEY: u8 = 1 << 6;

const NS_PER_MS: u64 = 1_000_000;
/// A locator's bits: the start in the low bits, the length in the high ones and the tail in the three between.
const START_BITS: u32 = LOCATOR_START_LIMIT.trailing_zeros();
const START_MASK: u64 = LOCATOR_START_LIMIT - 1;
const LEN_SHIFT: u32 = u64::BITS - LOCATOR_LEN_LIMIT.trailing_zeros();

const _: () = assert!(
    LEN_SHIFT == START_BITS + 3,
    "an extent's varint holds a tail of three bits"
);

/// What a block's coded records predict the next record's fields from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Context {
    session: u64,
    removed_session: u64,
    version: u64,
    slot: u64,
    incarnation: u64,
    birth: u64,
    lifetime: u32,
    tail: u16,
    end: u64,
    len: u32,
}

impl Context {
    /// The context at the start of a block that `session` wrote.
    pub(super) fn of(session: u64) -> Self {
        Self {
            session,
            removed_session: session,
            version: 0,
            slot: 0,
            incarnation: 0,
            birth: 0,
            lifetime: 0,
            tail: 0,
            end: 0,
            len: 1,
        }
    }
}

fn put_varint(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push(value as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

/// Takes one varint off `bytes` in its shortest form: at most ten bytes, the tenth of at most one bit, and a last
/// group above zero wherever a group stands before it.
fn varint(bytes: &mut &[u8]) -> Option<u64> {
    let mut value = 0_u64;
    for index in 0..10 {
        let (&byte, rest) = bytes.split_first()?;
        *bytes = rest;
        let group = u64::from(byte & 0x7f);
        if index == 9 && group > 1 {
            return None;
        }
        value |= group << (7 * index);
        if byte & 0x80 == 0 {
            return (index == 0 || byte != 0).then_some(value);
        }
    }
    None
}

/// The zigzag of the wrapping difference `value - base`.
fn zigzag(value: u64, base: u64) -> u64 {
    let delta = value.wrapping_sub(base) as i64;
    ((delta << 1) ^ (delta >> 63)) as u64
}

/// The value whose zigzag difference from `base` is `coded`.
fn unzigzag(coded: u64, base: u64) -> u64 {
    base.wrapping_add((coded >> 1) ^ (coded & 1).wrapping_neg())
}

fn put_delta(out: &mut Vec<u8>, value: u64, base: u64) {
    put_varint(out, zigzag(value, base));
}

fn delta(bytes: &mut &[u8], base: u64) -> Option<u64> {
    varint(bytes).map(|coded| unzigzag(coded, base))
}

/// Writes the slot and the incarnation of `allocation`, `slot << 32 | incarnation`, each against the last coded.
fn put_allocation(out: &mut Vec<u8>, ctx: &mut Context, allocation: u64) {
    let (slot, incarnation) = (allocation >> 32, allocation & u64::from(u32::MAX));
    put_delta(out, slot, ctx.slot);
    put_delta(out, incarnation, ctx.incarnation);
    (ctx.slot, ctx.incarnation) = (slot, incarnation);
}

fn allocation(bytes: &mut &[u8], ctx: &mut Context) -> Option<u64> {
    let slot = delta(bytes, ctx.slot)?;
    let incarnation = delta(bytes, ctx.incarnation)?;
    let both = slot <= u64::from(u32::MAX) && incarnation <= u64::from(u32::MAX);
    both.then(|| {
        (ctx.slot, ctx.incarnation) = (slot, incarnation);
        slot << 32 | incarnation
    })
}

/// Writes the differences that `flags` states, of a session against `session` and of a version against the context's.
fn put_marked(out: &mut Vec<u8>, flags: u8, (value, base): (u64, u64), version: (u64, u64)) {
    if flags & SESSION != 0 {
        put_delta(out, value, base);
    }
    if flags & VERSION != 0 {
        put_delta(out, version.0, version.1);
    }
}

/// Reads what [`put_marked`] wrote: a stated difference is above zero (ONE-CODE).
fn marked(bytes: &mut &[u8], flags: u8, session: u64, version: u64) -> Option<(u64, u64)> {
    let mut read = |flag: u8, base: u64| match flags & flag {
        0 => Some(base),
        _ => delta(bytes, base).filter(|value| *value != base),
    };
    let session = read(SESSION, session)?;
    Some((session, read(VERSION, version)?))
}

fn put_removed(out: &mut Vec<u8>, ctx: &mut Context, identity: &Identity, cause: Cause) {
    let mut flags = (cause as u8) << CAUSE_SHIFT;
    flags |= u8::from(identity.session != ctx.removed_session) * SESSION;
    flags |= u8::from(identity.version != ctx.version) * VERSION;
    out.push(flags);
    out.extend_from_slice(&identity.key);
    put_allocation(out, ctx, identity.allocation);
    let session = (identity.session, ctx.removed_session);
    put_marked(out, flags, session, (identity.version, ctx.version));
    (ctx.removed_session, ctx.version) = (identity.session, identity.version);
}

fn removed(bytes: &mut &[u8], ctx: &mut Context) -> Option<(Identity, Cause)> {
    let (&flags, rest) = bytes.split_first()?;
    let causes = [Cause::Evict, Cause::Invalidate, Cause::Expire];
    let cause = *causes.get(usize::from(flags >> CAUSE_SHIFT))?;
    let (key, rest) = rest.split_first_chunk::<32>()?;
    *bytes = rest;
    let allocation = allocation(bytes, ctx)?;
    let (session, version) = marked(bytes, flags, ctx.removed_session, ctx.version)?;
    (ctx.removed_session, ctx.version) = (session, version);
    let identity = Identity {
        key: *key,
        allocation,
        session,
        version,
    };
    Some((identity, cause))
}

/// The birth of an expiry pair: the deadline less the lifetime, wrapping, so every pair has one.
fn birth(deadline_ns: u64, lifetime_ms: u32) -> u64 {
    deadline_ns.wrapping_sub(u64::from(lifetime_ms) * NS_PER_MS)
}

fn put_inserted(out: &mut Vec<u8>, ctx: &mut Context, entry: &CaptureEntry, same_key: bool) {
    let expires = (entry.deadline_ns, entry.lifetime_ms) != (0, 0);
    let mut flags = u8::from(entry.session != ctx.session) * SESSION;
    flags |= u8::from(entry.version != ctx.version) * VERSION;
    flags |= u8::from(expires) * EXPIRES;
    flags |= u8::from(expires && entry.lifetime_ms != ctx.lifetime) * LIFETIME;
    flags |= u8::from(entry.tail != ctx.tail) * TAIL;
    flags |= u8::from(entry.extents.len() != 1) * COUNT;
    flags |= u8::from(same_key) * SAME_KEY;
    out.push(flags);
    if !same_key {
        out.extend_from_slice(&entry.key);
    }
    put_allocation(out, ctx, entry.allocation);
    let session = (entry.session, ctx.session);
    put_marked(out, flags, session, (entry.version, ctx.version));
    (ctx.session, ctx.version) = (entry.session, entry.version);
    if expires {
        if flags & LIFETIME != 0 {
            put_delta(out, u64::from(entry.lifetime_ms), u64::from(ctx.lifetime));
            ctx.lifetime = entry.lifetime_ms;
        }
        let birth = birth(entry.deadline_ns, entry.lifetime_ms);
        put_delta(out, birth, ctx.birth);
        ctx.birth = birth;
    }
    if flags & TAIL != 0 {
        put_varint(out, u64::from(entry.tail));
        ctx.tail = entry.tail;
    }
    if flags & COUNT != 0 {
        put_varint(out, entry.extents.len() as u64);
    }
    for &bits in &entry.extents {
        // A shaped entry's extent is direct: its length is 1 to 64 units and takes one byte.
        let (start, tail, len) = (
            bits & START_MASK,
            bits >> START_BITS & 7,
            (bits >> LEN_SHIFT) as u32,
        );
        let other = len != ctx.len;
        put_varint(
            out,
            zigzag(start, ctx.end) << 4 | tail << 1 | u64::from(other),
        );
        if other {
            out.push(len as u8);
        }
        (ctx.end, ctx.len) = (start + u64::from(len), len);
    }
}

fn inserted(
    bytes: &mut &[u8],
    ctx: &mut Context,
    removed: Option<&[u8; 32]>,
) -> Option<CaptureEntry> {
    let (&flags, rest) = bytes.split_first()?;
    *bytes = rest;
    let lone = flags & (LIFETIME | EXPIRES) == LIFETIME;
    if flags & 0x80 != 0 || lone || (flags & SAME_KEY != 0 && removed.is_none()) {
        return None;
    }
    let key = match (flags & SAME_KEY != 0, removed) {
        (true, Some(key)) => *key,
        _ => {
            let (key, rest) = bytes.split_first_chunk::<32>()?;
            *bytes = rest;
            // A key that equals the removed half's is elided (ONE-CODE).
            (removed != Some(key)).then_some(*key)?
        }
    };
    let allocation = allocation(bytes, ctx)?;
    let (session, version) = marked(bytes, flags, ctx.session, ctx.version)?;
    (ctx.session, ctx.version) = (session, version);
    let (mut deadline_ns, mut lifetime_ms) = (0, 0);
    if flags & EXPIRES != 0 {
        if flags & LIFETIME != 0 {
            let stated = u32::try_from(delta(bytes, u64::from(ctx.lifetime))?).ok()?;
            ctx.lifetime = (stated != ctx.lifetime).then_some(stated)?;
        }
        ctx.birth = delta(bytes, ctx.birth)?;
        lifetime_ms = ctx.lifetime;
        deadline_ns = ctx.birth.wrapping_add(u64::from(lifetime_ms) * NS_PER_MS);
        if (deadline_ns, lifetime_ms) == (0, 0) {
            return None;
        }
    }
    let mut stated = |flag: u8, unstated: u64, limit: u64| match flags & flag {
        0 => Some(unstated),
        _ => varint(bytes).filter(|value| *value != unstated && *value <= limit),
    };
    let tail = stated(TAIL, u64::from(ctx.tail), u64::from(u16::MAX))? as u16;
    ctx.tail = tail;
    let count = stated(COUNT, 1, EXTENT_LIMIT)? as usize;
    let mut extents = Vec::with_capacity(count);
    for _ in 0..count {
        let coded = varint(bytes)?;
        let start = unzigzag(coded >> 4, ctx.end);
        if coded & 1 != 0 {
            let (&len, rest) = bytes.split_first()?;
            *bytes = rest;
            ctx.len = (u32::from(len) != ctx.len).then_some(u32::from(len))?;
        }
        if start > START_MASK {
            return None;
        }
        ctx.end = start + u64::from(ctx.len);
        extents.push(u64::from(ctx.len) << LEN_SHIFT | (coded >> 1 & 7) << START_BITS | start);
    }
    let entry = CaptureEntry {
        key,
        allocation,
        session,
        version,
        deadline_ns,
        lifetime_ms,
        tail,
        extents,
    };
    shaped(&entry).then_some(entry)
}

/// Appends the body of `record` under `ctx` to `out` and returns its kind byte. Returns `None`, with `out` and
/// `ctx` as they stood, for an entry that fails [`shaped`]; a writer frames shaped entries alone.
pub(super) fn encode(record: &Record, ctx: &mut Context, out: &mut Vec<u8>) -> Option<u8> {
    match record {
        Record::Insert(entry) => {
            shaped(entry).then(|| put_inserted(out, ctx, entry, false))?;
            Some(INSERT)
        }
        Record::Remove { identity, cause } => {
            put_removed(out, ctx, identity, *cause);
            Some(REMOVE)
        }
        Record::Replace { old, cause, new } => {
            shaped(new).then(|| put_removed(out, ctx, old, *cause))?;
            put_inserted(out, ctx, new, old.key == new.key);
            Some(REPLACE)
        }
    }
}

/// The record of kind byte `kind` whose body under `ctx` is `bytes`. Returns `None`, with `ctx` as it stood, for
/// bytes other than exactly one body.
pub(super) fn decode(kind: u8, mut bytes: &[u8], ctx: &mut Context) -> Option<Record> {
    let mut next = *ctx;
    let record = match kind {
        INSERT => Record::Insert(inserted(&mut bytes, &mut next, None)?),
        REMOVE => {
            let (identity, cause) = removed(&mut bytes, &mut next)?;
            Record::Remove { identity, cause }
        }
        REPLACE => {
            let (old, cause) = removed(&mut bytes, &mut next)?;
            let new = inserted(&mut bytes, &mut next, Some(&old.key))?;
            Record::Replace { old, cause, new }
        }
        _ => return None,
    };
    bytes.is_empty().then(|| {
        *ctx = next;
        record
    })
}

/// The payload bytes before the first part, as in `delta`: the first part's sequence, the part count and the
/// block's distance from the first LSN of its write command.
pub(super) const PARTS_AT: usize = 10;
const COUNT_AT: usize = 8;
/// The bytes before the body of a record's one part, a little-endian word: the kind in bits 0 and 1, zero in bit 3
/// and the body's length in bits 4 to 15. A part takes its sequence from its place: a block's first part is of the
/// payload's sequence and each later part of the next one (SEQ-IS-LINEARIZATION in `suffix`).
pub(super) const HEAD: usize = 2;
/// The bytes before the body of one part of a record of several: the head with bit 2 set, then the part's index
/// and the record's part count.
pub(super) const WIDE_HEAD: usize = 6;
const WIDE: u16 = 1 << 2;

/// Packs records into block payloads of `room` bytes in push order, as `delta::Packer` does: a payload seals once
/// its free bytes number a wide head's or fewer, a body that passes its block fills it, and each later part opens
/// the next block.
#[derive(Debug)]
pub(super) struct Packer {
    room: usize,
    session: u64,
    ctx: Context,
    pub(super) open: Vec<u8>,
    pub(super) sealed: Vec<Vec<u8>>,
    body: Vec<u8>,
}

impl Packer {
    /// A packer of payloads of `room` bytes for the blocks of `session`.
    ///
    /// # Panics
    ///
    /// If `room` holds under one body byte behind a payload's prefix and a wide head, or a part's length could pass
    /// the twelve bits a head gives it.
    pub(super) fn new(room: usize, session: u64) -> Self {
        assert!(
            room > PARTS_AT + WIDE_HEAD && room - PARTS_AT - HEAD < 1 << 12,
            "a head holds a part's length"
        );
        Self {
            room,
            session,
            ctx: Context::of(session),
            open: Vec::new(),
            sealed: Vec::new(),
            body: Vec::new(),
        }
    }

    fn full(&self) -> bool {
        !self.open.is_empty() && self.room - self.open.len() <= WIDE_HEAD
    }

    /// Seals the open payload where it holds a part, and opens one at `seq` under the block's first context.
    fn start(&mut self, seq: u64) {
        self.seal();
        self.open.extend_from_slice(&seq.to_le_bytes());
        self.open.extend_from_slice(&[0; PARTS_AT - COUNT_AT]);
        self.ctx = Context::of(self.session);
    }

    fn part(&mut self, kind: u8, wide: Option<(u16, u16)>, body: &[u8]) {
        let head = u16::from(kind) | (u16::from(wide.is_some()) * WIDE) | (body.len() as u16) << 4;
        self.open.extend_from_slice(&head.to_le_bytes());
        if let Some((index, count)) = wide {
            self.open.extend_from_slice(&index.to_le_bytes());
            self.open.extend_from_slice(&count.to_le_bytes());
        }
        self.open.extend_from_slice(body);
        self.open[COUNT_AT] += 1;
    }

    /// Appends `record` as sequence `seq`; `None`, with nothing appended, for an entry that fails `shaped`.
    pub(super) fn push(&mut self, seq: u64, record: &Record) -> Option<()> {
        let entry = match record {
            Record::Insert(entry) | Record::Replace { new: entry, .. } => Some(entry),
            Record::Remove { .. } => None,
        };
        if !entry.is_none_or(shaped) {
            return None;
        }
        if self.open.is_empty() || self.full() {
            self.start(seq);
        }
        let (mut body, mut ctx) = (std::mem::take(&mut self.body), self.ctx);
        body.clear();
        let kind = encode(record, &mut ctx, &mut body).expect("a shaped entry has a body");
        let free = self.room - self.open.len();
        if body.len() <= free - HEAD {
            self.part(kind, None, &body);
            self.ctx = ctx;
        } else {
            // BLOCK-ALONE: the body was coded under the context its first part met, and every block's context stands.
            let (first, later) = (free - WIDE_HEAD, self.room - PARTS_AT - WIDE_HEAD);
            let count = 1 + (body.len() - first).div_ceil(later);
            let count =
                u16::try_from(count).expect("a body of EXTENT_LIMIT extents takes few parts");
            self.part(kind, Some((0, count)), &body[..first]);
            for (index, chunk) in (1..count).zip(body[first..].chunks(later)) {
                self.start(seq);
                self.part(kind, Some((index, count)), chunk);
            }
        }
        self.body = body;
        if self.full() {
            self.seal();
        }
        Some(())
    }

    /// Closes the open payload when it holds a part.
    pub(super) fn seal(&mut self) {
        if !self.open.is_empty() {
            self.open.resize(self.room, 0);
            self.sealed.push(std::mem::take(&mut self.open));
        }
    }
}

/// One part of a payload, with the sequence its place in the block gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Part<'a> {
    pub(super) seq: u64,
    pub(super) kind: u8,
    pub(super) index: u16,
    pub(super) count: u16,
    pub(super) body: &'a [u8],
}

/// The parts of `payload`. Returns `None` for bytes other than a sealed payload's: a kind of zero, a reserved bit,
/// an empty body, a wide part that is neither a block's first nor its last, a part past the payload, or a byte
/// above zero behind the last part.
pub(super) fn parts(payload: &[u8]) -> Option<Vec<Part<'_>>> {
    let (base, rest) = payload.split_first_chunk::<8>()?;
    let (&[stated, _distance], mut rest) = rest.split_first_chunk::<2>()?;
    let mut seq = u64::from_le_bytes(*base);
    let mut parts = Vec::with_capacity(usize::from(stated));
    for at in 0..stated {
        let (head, behind) = rest.split_first_chunk::<2>()?;
        let head = u16::from_le_bytes(*head);
        let (kind, len) = ((head & 3) as u8, usize::from(head >> 4));
        let (mut index, mut count, mut behind) = (0, 1, behind);
        if head & WIDE != 0 {
            let (places, rest) = behind.split_first_chunk::<4>()?;
            index = u16::from_le_bytes([places[0], places[1]]);
            count = u16::from_le_bytes([places[2], places[3]]);
            behind = rest;
            if count < 2 || index >= count {
                return None;
            }
            // A part behind a record's first opens its block, and a part ahead of its last closes it.
            if !((index == 0 || at == 0) && (index + 1 == count || at + 1 == stated)) {
                return None;
            }
        }
        if kind == 0 || head & 8 != 0 || len == 0 {
            return None;
        }
        seq = seq.checked_add(u64::from(at > 0))?;
        let (body, behind) = behind.split_at_checked(len)?;
        parts.push(Part {
            seq,
            kind,
            index,
            count,
            body,
        });
        rest = behind;
    }
    let closed = parts.last().is_none_or(|last| last.index + 1 == last.count);
    // A part ahead of its record's last fills its block.
    (rest.iter().all(|&byte| byte == 0) && (closed || rest.is_empty())).then_some(parts)
}

/// Reads a session's blocks in LSN order into records.
#[derive(Debug)]
pub(super) struct Reader {
    session: u64,
    /// The record whose parts so far ended a block: its first part's places, its body so far, and the context its
    /// first part met, `None` behind a body that failed.
    open: Option<(Part<'static>, Vec<u8>, Option<Context>)>,
}

impl Reader {
    pub(super) fn new(session: u64) -> Self {
        Self {
            session,
            open: None,
        }
    }

    /// Appends to `out` each record that `payload` ends, with its sequence, and `None` in the place of a body that
    /// fails and of each body behind it in the block (FAILED-BODY-ENDS-BLOCK). Returns `None`, with `out` as it
    /// stood, for a payload that is other than a part stream or that leaves the record open before it; that record
    /// is then dropped.
    pub(super) fn block(
        &mut self,
        payload: &[u8],
        out: &mut Vec<(u64, Option<Record>)>,
    ) -> Option<()> {
        let mut open = self.open.take();
        let parts = parts(payload)?;
        let mut ctx = Some(Context::of(self.session));
        let mut ended = Vec::with_capacity(parts.len());
        for part in parts {
            match (part.index, part.count) {
                (0, 1) if open.is_none() => {
                    let record = ctx
                        .as_mut()
                        .and_then(|ctx| decode(part.kind, part.body, ctx));
                    ctx = ctx.filter(|_| record.is_some());
                    ended.push((part.seq, record));
                }
                (0, _) if open.is_none() && part.count > 1 => {
                    let head = Part { body: &[], ..part };
                    open = Some((head, part.body.to_vec(), ctx));
                }
                (index, count) => {
                    let (head, mut body, met) = open.take()?;
                    let next = head.index + 1;
                    if (head.seq, head.kind, head.count, next)
                        != (part.seq, part.kind, count, index)
                    {
                        return None;
                    }
                    body.extend_from_slice(part.body);
                    if next + 1 == count {
                        // BLOCK-ALONE: the record reads under the context its first part met, and the block's stands.
                        let record = met.and_then(|mut met| decode(head.kind, &body, &mut met));
                        ended.push((head.seq, record));
                    } else {
                        open = Some((Part { index, ..head }, body, met));
                    }
                }
            }
        }
        self.open = open;
        out.append(&mut ended);
        Some(())
    }
}
