//! Delta blocks: the self-validating units of a tenure's mutation suffix, their region of the metadata prefix, and
//! the record codec that packs membership mutations into them and reads them back.
//!
//! - The delta region is the prefix after the checkpoint slots: `J = M - (9 + K·S)` blocks, LSN `L` at prefix unit
//!   `9 + K·S + (L mod J)`. A unit may hold the block of an earlier LSN, which the identity check refuses.
//! - BLOCK-IDENTITY: block `L` of session `s` is a one-extent record header with key [`key`]`(shard)`, allocation
//!   and version `L`, session `s` and one chunk crc, so a block of another LSN, session or shard fails as `Header`.
//! - Payload: `0..8` the first part's sequence, `8` the part count, `9` the block's distance from the first LSN of
//!   its write command, 0 to 255, the parts, then zeros. A part is `kind u8,
//!   zero u8, len u16, seq u64, index u16, count u16` and `len` body bytes; a record is its `count` parts in index
//!   order, and a part ends short of its block only when its record ends, so a record spans consecutive blocks.
//! - PAD: A zero-part block qualifies as a pad only if payload bytes `0..8` equal [`PAD_MARK`] and every byte after
//!   the distance byte is zero. [`Assembler::admit`] accepts a pad exactly when `self.open` is `None`.
//! - BLOCK-NAMES-COMMAND: a block names its command by the command's first LSN, its own LSN less the distance in
//!   payload byte 9, which lies under the chunk crc ([`command`]). The writer sends one command at a time and starts
//!   it at its durable end, so a block that names the first LSN `S` proves a completed write of every block below
//!   `S`. A block at distance 0 is the first block of its command, so a log whose every block states 0 holds
//!   commands of one block. A writer states a distance below [`COMMAND_BLOCKS`]. A reader admits a distance below
//!   [`COMMAND_BLOCKS_READ`] on every device kind. `decode` returns `Content` if the distance exceeds the block's
//!   LSN.
//! - RUN: a part of kind `packed::RUN` holds a run of whole records in place of one record's part, and its second byte
//!   holds the run's mask. [`decode`] gives one [`Part`] for each record of a run, so every rule on a part of one whole
//!   record holds for it; [`packed`] states the run's bytes. A block may hold runs beside other parts, in any order.
//! - RECORD-ATOMIC: both halves of a REPLACE reach a reader in one record, and neither applies until that record
//!   decodes whole, every part arrived and [`Record::decode`] returning it. What each half of a decoded REPLACE then
//!   does is the replay's: FRONTIER and NO-SKIP of `delta_replay`, under which the REMOVE half excludes its identity
//!   also where the INSERT half fails the reader's check, which leaves a content hole in place of the insert.
//!   Multibyte fields are little-endian, except the shard inside [`key`].

use std::borrow::Cow;

pub use crate::failover::records::delta_blocks as blocks;
use crate::index::Key;
use crate::net::ownership::Shard;

use super::super::device::BlockWrite;
use super::super::extent::{ExtentLocator, LOCATOR_START_LIMIT};
use super::super::geometry::{DIRECT_UNITS, EXTENT_LIMIT};
use super::super::record::{
    Crc32c, ExpectedHeader, ExtentPosition, HeaderMismatch, RecordIdentity, encode_header, framing,
    header_bytes, verify_header,
};
use super::capture::CaptureEntry;
pub use super::checkpoint::UNIT_LEN;
use super::checkpoint::layout;
use super::load_guard::{apart_in_bounds, entry_in_bounds};
use super::packed::{self, RUN, Run};
use super::sector::{self, WriteId};

/// The bytes before a part's body.
pub const PART_HEADER: usize = 16;

/// The payload bytes before the first part.
pub(super) const PARTS_AT: usize = 10;

/// The payload byte that holds the block's part count.
const COUNT_AT: usize = 8;

/// The payload byte that holds the block's distance from the first LSN of its write command.
const COMMAND_AT: usize = 9;

/// The most blocks one write command of a suffix log carries. A writer states a distance below it.
pub const COMMAND_BLOCKS: u64 = 256;

/// The most blocks of one write command that a reader admits on every device kind. The distance byte holds each
/// distance below it.
pub const COMMAND_BLOCKS_READ: u64 = 256;

/// A pad stores this marker in payload bytes `0..8`.
pub const PAD_MARK: [u8; 8] = *b"IMGCKPAD";

const KEY_PREFIX: [u8; 8] = *b"IMGCKDL1";
const SECTORED_KEY_PREFIX: [u8; 8] = *b"IMGCKDS1";
pub(crate) const KEY_PREFIXES: [[u8; 8]; 2] = [KEY_PREFIX, SECTORED_KEY_PREFIX];

/// The delta key of `shard`: `"IMGCKDL1"`, the shard big-endian, then zeros; no content hash of an object equals it.
pub fn key(shard: Shard) -> [u8; 32] {
    let mut key = [0; 32];
    key[..8].copy_from_slice(&KEY_PREFIX);
    key[8..12].copy_from_slice(&shard.get().to_be_bytes());
    key
}

/// For the same `shard`, [`sectored_key`] and [`key`] differ only in their eight-byte prefix.
pub fn sectored_key(shard: Shard) -> [u8; 32] {
    let mut key = key(shard);
    key[..8].copy_from_slice(&SECTORED_KEY_PREFIX);
    key
}

/// `claims` tests shard and session membership using only the key and session from the header prefix.
pub fn claims(unit: &[u8], shard: Shard, floor: u64) -> bool {
    framing(unit).is_some_and(|(named, session, ..)| {
        session >= floor && (named == key(shard) || named == sectored_key(shard))
    })
}

/// Which block a unit must hold: the shard, the writing tenure's session and the LSN.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Block {
    pub shard: Shard,
    pub session: u64,
    pub lsn: u64,
}

impl Block {
    fn identity(self) -> RecordIdentity {
        RecordIdentity {
            key: key(self.shard),
            allocation: self.lsn,
            session: self.session,
            version: self.lsn,
        }
    }

    fn sectored(self) -> RecordIdentity {
        RecordIdentity {
            key: sectored_key(self.shard),
            ..self.identity()
        }
    }

    fn write(self) -> WriteId {
        WriteId {
            session: self.session,
            sequence: self.lsn,
        }
    }
}

/// The identity of one membership incarnation, as its record header carries it.
pub type Identity = RecordIdentity;

pub fn identity_of(entry: &CaptureEntry) -> Identity {
    Identity {
        key: entry.key,
        allocation: entry.allocation,
        session: entry.session,
        version: entry.version,
    }
}

/// Why a REMOVE excluded its identity, or, on a REPLACE, `Evict` by the FILL writer's convention: replay validates the
/// byte and takes a record's effects from its kind and identities.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Cause {
    Evict = 0,
    Invalidate = 1,
    Expire = 2,
}

#[cfg(any(test, fuzzing))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Record {
    Insert(CaptureEntry),
    Remove {
        identity: Identity,
        cause: Cause,
    },
    /// The removal of `old` and the insert of `new` in one record: neither applies until the record decodes whole
    /// (RECORD-ATOMIC). A replay then excludes `old` whatever its check of `new` finds, and applies the insert of
    /// `new` only where that check passes and the record stands before its suffix's first hole (FRONTIER and NO-SKIP
    /// in `delta_replay`). `cause` is `Evict` by the FILL writer's convention.
    Replace {
        old: Identity,
        cause: Cause,
        new: CaptureEntry,
    },
    Move(Move),
    Short {
        old: Short,
        cause: Cause,
        new: Option<CaptureEntry>,
    },
}

pub type Name = (u64, u64);

pub fn name_of(identity: &Identity) -> Name {
    (identity.allocation, identity.session)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Removed {
    pub name: Name,
    pub rest: Option<(Key, u64)>,
}

impl Removed {
    pub fn names(&self, entry: &Identity) -> bool {
        self.name == name_of(entry)
            && (self.rest).is_none_or(|rest| rest == (entry.key, entry.version))
    }

    pub fn whole(&self) -> Option<Identity> {
        let ((allocation, session), (key, version)) = (self.name, self.rest?);
        Some(Identity {
            key,
            allocation,
            session,
            version,
        })
    }
}

impl From<Identity> for Removed {
    fn from(identity: Identity) -> Self {
        Self {
            name: name_of(&identity),
            rest: Some((identity.key, identity.version)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Short {
    pub allocation: u64,
    pub session: Option<u64>,
}

impl Short {
    fn of(identity: &Identity, own: u64) -> Self {
        Self {
            allocation: identity.allocation,
            session: (identity.session != own).then_some(identity.session),
        }
    }

    fn len(self) -> usize {
        SHORT_LEN + self.session.map_or(0, |_| size_of::<u64>())
    }

    pub fn removed(self, own: u64) -> Removed {
        Removed {
            name: (self.allocation, self.session.unwrap_or(own)),
            rest: None,
        }
    }

    pub(crate) fn write(&self, cause: Cause, placed: bool, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.allocation.to_le_bytes());
        let earlier = if self.session.is_some() { EARLIER } else { 0 };
        out.push(cause as u8 | earlier | if placed { PLACED } else { 0 });
        if let Some(session) = self.session {
            out.extend_from_slice(&session.to_le_bytes());
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Move {
    pub identity: Identity,
    pub from: u64,
    pub to: u64,
}

#[cfg(any(test, fuzzing))]
impl Move {
    pub(crate) fn write(&self, out: &mut Vec<u8>) {
        put_identity(out, &self.identity);
        out.extend_from_slice(&self.from.to_le_bytes());
        out.extend_from_slice(&self.to.to_le_bytes());
    }
}

const INSERT: u8 = 1;
const REMOVE: u8 = 2;
const REPLACE: u8 = 3;
/// An INSERT body of kind `INSERT_PLACED` ends with the eight bytes of its entry's place.
pub(crate) const INSERT_PLACED: u8 = 4;
/// The INSERT half of a REPLACE body of kind `REPLACE_PLACED` ends with the eight bytes of its entry's place.
pub(crate) const REPLACE_PLACED: u8 = 5;
pub(crate) const MOVE: u8 = 6;
pub(crate) const REMOVE_SHORT: u8 = 7;
pub(crate) const REPLACE_SHORT: u8 = 8;

const EARLIER: u8 = 0x80;
const PLACED: u8 = 0x40;

#[cfg(test)]
thread_local! {
    /// `KINDS_READ` holds the highest kind byte this thread's reader admits.
    pub(crate) static KINDS_READ: std::cell::Cell<u8> = const { std::cell::Cell::new(RUN) };
}

/// The highest kind byte a block's part may state.
fn kinds_read() -> u8 {
    #[cfg(test)]
    return KINDS_READ.with(std::cell::Cell::get);
    #[cfg(not(test))]
    RUN
}

const PLACE_LEN: usize = 8;

/// The bytes of a REMOVE body.
pub(super) const REMOVE_LEN: usize = 57;
pub(super) const MOVE_LEN: usize = 72;
pub(super) const SHORT_LEN: usize = 9;
/// The bytes of an INSERT body before its extents.
pub(super) const INSERT_FIXED: usize = 72;
/// The bytes of the widest body, a REPLACE of `EXTENT_LIMIT` extents.
const BODY_LIMIT: usize = replace_len(EXTENT_LIMIT as usize);

/// The body bytes of a REPLACE whose entry holds `extents` extent rows: the widest record a FILL of that many
/// extents appends, since a FILL over an incumbent records the incumbent's identity beside its own entry.
pub(super) const fn replace_len(extents: usize) -> usize {
    REMOVE_LEN + INSERT_FIXED + 8 * extents
}

/// A record's content as its writer holds it: the identity it excludes with the cause, the entry it installs, or
/// both for a replacement. The appender writes a record from these borrowed halves, so the writer keeps its entry.
#[derive(Debug, Clone, Copy)]
pub struct Change<'a> {
    pub removed: Option<(&'a Identity, Cause)>,
    pub inserted: Option<&'a CaptureEntry>,
    pub place: Option<u64>,
}

/// The kind byte and body length of a [`Change`] whose entry, when it has one, passed [`shaped`]; only
/// [`Change::frame`] builds one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame {
    kind: u8,
    len: usize,
}

impl Frame {
    pub(super) fn parts(self) -> (u8, usize) {
        (self.kind, self.len)
    }
}

impl Change<'_> {
    /// The change's [`Frame`], or `None` for a change with neither half or an entry that fails [`shaped`];
    /// `sorted` is the check's scratch space. When `short` is `Some(session)`, `frame` uses the short removal form for a
    /// block from `session`.
    pub fn frame(&self, short: Option<u64>, sorted: &mut Vec<u64>) -> Option<Frame> {
        let kind = match (self.removed, self.inserted, self.place, short) {
            (None, Some(_), None, _) => INSERT,
            (None, Some(_), Some(_), _) => INSERT_PLACED,
            (Some(_), None, _, None) => REMOVE,
            (Some(_), Some(_), None, None) => REPLACE,
            (Some(_), Some(_), Some(_), None) => REPLACE_PLACED,
            (Some(_), None, _, Some(_)) => REMOVE_SHORT,
            (Some(_), Some(_), _, Some(_)) => REPLACE_SHORT,
            (None, None, ..) => return None,
        };
        let mut wide = |entry: &CaptureEntry| {
            let (shaped, place) = match self.place {
                Some(place) => (
                    apart(entry) && names_apart(entry.extents[0], place),
                    PLACE_LEN,
                ),
                None => (shaped_in(entry, sorted), 0),
            };
            shaped.then_some(INSERT_FIXED + 8 * entry.extents.len() + place)
        };
        let gone = |(old, _): (&Identity, Cause)| {
            short.map_or(REMOVE_LEN, |own| Short::of(old, own).len())
        };
        let len = self.removed.map_or(0, gone) + self.inserted.map_or(Some(0), &mut wide)?;
        Some(Frame { kind, len })
    }

    /// Appends to `out` the body of a change that has a [`frame`](Self::frame) under the same `short`.
    pub fn write(&self, short: Option<u64>, out: &mut Vec<u8>) {
        match (self.removed, short) {
            (Some((identity, cause)), Some(own)) => {
                let placed = self.inserted.and(self.place).is_some();
                Short::of(identity, own).write(cause, placed, out);
            }
            (Some((identity, cause)), None) => {
                put_identity(out, identity);
                out.push(cause as u8);
            }
            (None, _) => {}
        }
        if let Some(entry) = self.inserted {
            put_identity(out, &identity_of(entry));
            // The deadline, lifetime, tail and extent count, little-endian, as one 16-byte word.
            let (tail, count) = (u128::from(entry.tail), entry.extents.len() as u128);
            let timers = u128::from(entry.deadline_ns) | u128::from(entry.lifetime_ms) << 64;
            out.extend_from_slice(&(timers | tail << 96 | count << 112).to_le_bytes());
            for extent in &entry.extents {
                out.extend_from_slice(&extent.to_le_bytes());
            }
            if let Some(place) = self.place {
                out.extend_from_slice(&place.to_le_bytes());
            }
        }
    }
}

#[cfg(any(test, fuzzing))]
impl Record {
    /// The record's content, borrowed.
    #[cfg(test)]
    pub(crate) fn change(&self) -> Change<'_> {
        match self {
            Self::Insert(entry) => Change {
                removed: None,
                inserted: Some(entry),
                place: None,
            },
            Self::Remove { identity, cause } => Change {
                removed: Some((identity, *cause)),
                inserted: None,
                place: None,
            },
            Self::Replace { old, cause, new } => Change {
                removed: Some((old, *cause)),
                inserted: Some(new),
                place: None,
            },
            Self::Move(_) | Self::Short { .. } => Change {
                removed: None,
                inserted: None,
                place: None,
            },
        }
    }

    /// The kind byte and body bytes, or `None` for an entry that fails [`shaped`].
    #[cfg(test)]
    pub(crate) fn body(&self) -> Option<(u8, Vec<u8>)> {
        let change = self.change();
        let Frame { kind, len } = change.frame(None, &mut Vec::new())?;
        let mut out = Vec::with_capacity(len);
        change.write(None, &mut out);
        Some((kind, out))
    }

    /// The record of kind byte `kind` with body `bytes`, or `None` when the bytes are not exactly one body.
    pub fn decode(kind: u8, bytes: &[u8]) -> Option<Self> {
        if kind == MOVE {
            return moved(bytes).map(Self::Move);
        }
        let (removed, inserted) = halves(kind, bytes, 0)?;
        let new = inserted.map(|new| new.entry());
        let Some((_, cause)) = removed else {
            return new.map(Self::Insert);
        };
        if matches!(kind, REMOVE_SHORT | REPLACE_SHORT) {
            let (old, ..) = short(bytes)?;
            return Some(Self::Short { old, cause, new });
        }
        let identity = identity(bytes);
        Some(match new {
            Some(new) => Self::Replace {
                old: identity,
                cause,
                new,
            },
            None => Self::Remove { identity, cause },
        })
    }

    /// The record that a part of head `head` completes and the place its entry states. A record of a run whose removal
    /// names an object of the run's own session decodes as one that states no session.
    pub fn read(head: &Head, bytes: &[u8]) -> Option<(Self, Option<u64>)> {
        let Some(run) = &head.run else {
            let record = Self::decode(head.kind, bytes)?;
            return Some((record, place_of(head.kind, bytes)));
        };
        let (removed, inserted) = packed::halves(run, bytes)?;
        let place = inserted.and_then(|new| new.place);
        let new = inserted.map(|new| new.entry());
        let record = match removed {
            None => Self::Insert(new?),
            Some((gone, cause)) => {
                let (allocation, session) = gone.name;
                let session = (session != run.session()).then_some(session);
                let old = Short {
                    allocation,
                    session,
                };
                Self::Short { old, cause, new }
            }
        };
        Some((record, place))
    }
}

/// `inserted` returns `Inserted` only after `shaped_under` accepts the tail and extents. The extent words borrow the
/// INSERT body's bytes.
#[derive(Debug, Clone, Copy)]
pub struct Inserted<'a> {
    pub identity: Identity,
    pub deadline_ns: u64,
    pub lifetime_ms: u32,
    pub tail: u16,
    pub place: Option<u64>,
    words: &'a [[u8; 8]],
}

impl<'a> Inserted<'a> {
    /// The INSERT half of an entry of one extent, the word of `words`, or `None` where the word, `tail` or `place` fails
    /// the checks of an INSERT body.
    pub(super) fn single(
        identity: Identity,
        (deadline_ns, lifetime_ms): (u64, u32),
        tail: u16,
        (words, place): (&'a [[u8; 8]], Option<u64>),
    ) -> Option<Self> {
        let &[word] = words else {
            return None;
        };
        let extent = u64::from_le_bytes(word);
        let fits = match place {
            Some(place) => set_apart(extent, tail) && names_apart(extent, place),
            None => super::load_guard::direct(extent) && entry_in_bounds(1, tail),
        };
        fits.then_some(Self {
            identity,
            deadline_ns,
            lifetime_ms,
            tail,
            place,
            words,
        })
    }
}

impl Inserted<'_> {
    pub fn extents(&self) -> impl ExactSizeIterator<Item = u64> + Clone + '_ {
        self.words.iter().map(|word| u64::from_le_bytes(*word))
    }

    #[cfg(any(test, fuzzing))]
    pub fn entry(&self) -> CaptureEntry {
        CaptureEntry {
            key: self.identity.key,
            allocation: self.identity.allocation,
            session: self.identity.session,
            version: self.identity.version,
            deadline_ns: self.deadline_ns,
            lifetime_ms: self.lifetime_ms,
            tail: self.tail,
            extents: self.extents().collect(),
        }
    }
}

pub type Halves<'a> = (Option<(Removed, Cause)>, Option<Inserted<'a>>);

/// `halves` returns the REMOVE and INSERT halves when `bytes` encodes exactly one valid body for `kind` in a block of
/// session `own`; otherwise it returns `None`.
#[inline]
pub fn halves(kind: u8, bytes: &[u8], own: u64) -> Option<Halves<'_>> {
    match kind {
        INSERT => inserted(bytes).map(|new| (None, Some(new))),
        REMOVE => removal(bytes).map(|old| (Some(old), None)),
        REPLACE => {
            let old = removal(bytes.get(..REMOVE_LEN)?)?;
            let new = inserted(&bytes[REMOVE_LEN..])?;
            Some((Some(old), Some(new)))
        }
        INSERT_PLACED => placed(bytes).map(|new| (None, Some(new))),
        REPLACE_PLACED => {
            let old = removal(bytes.get(..REMOVE_LEN)?)?;
            let new = placed(&bytes[REMOVE_LEN..])?;
            Some((Some(old), Some(new)))
        }
        REMOVE_SHORT => {
            let (old, cause, place, rest) = short(bytes)?;
            (!place && rest.is_empty()).then(|| (Some((old.removed(own), cause)), None))
        }
        REPLACE_SHORT => {
            let (old, cause, place, rest) = short(bytes)?;
            let new = if place { placed(rest) } else { inserted(rest) }?;
            Some((Some((old.removed(own), cause)), Some(new)))
        }
        _ => None,
    }
}

/// [`halves`] of the record that a part of head `head` completes: a record of a run takes the values its run states.
#[inline]
pub fn halves_in<'a>(head: &Head, bytes: &'a [u8], own: u64) -> Option<Halves<'a>> {
    match &head.run {
        Some(run) => packed::halves(run, bytes),
        None => halves(head.kind, bytes, own),
    }
}

#[cfg(any(test, fuzzing))]
pub fn place_of(kind: u8, body: &[u8]) -> Option<u64> {
    halves(kind, body, 0)?.1?.place
}

fn put_identity(out: &mut Vec<u8>, identity: &Identity) {
    let words = [identity.allocation, identity.session, identity.version].map(u64::to_le_bytes);
    out.extend_from_slice(&identity.key);
    out.extend_from_slice(words.as_flattened());
}

pub(super) fn u64_at(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap())
}

pub(super) fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

pub(super) fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap())
}

fn identity(bytes: &[u8]) -> Identity {
    Identity {
        key: bytes[..32].try_into().unwrap(),
        allocation: u64_at(bytes, 32),
        session: u64_at(bytes, 40),
        version: u64_at(bytes, 48),
    }
}

fn cause(byte: u8) -> Option<Cause> {
    let causes = [Cause::Evict, Cause::Invalidate, Cause::Expire];
    causes.get(usize::from(byte)).copied()
}

fn removal(bytes: &[u8]) -> Option<(Removed, Cause)> {
    let cause = cause(*bytes.get(56)?)?;
    (bytes.len() == REMOVE_LEN).then(|| (identity(bytes).into(), cause))
}

fn short(bytes: &[u8]) -> Option<(Short, Cause, bool, &[u8])> {
    let (head, rest) = bytes.split_first_chunk::<SHORT_LEN>()?;
    let mark = head[8];
    let (session, rest) = match mark & EARLIER {
        0 => (None, rest),
        _ => {
            let (session, rest) = rest.split_first_chunk::<8>()?;
            (Some(u64::from_le_bytes(*session)), rest)
        }
    };
    let allocation = u64_at(head, 0);
    let cause = cause(mark & !(EARLIER | PLACED))?;
    Some((
        Short {
            allocation,
            session,
        },
        cause,
        mark & PLACED != 0,
        rest,
    ))
}

fn inserted(bytes: &[u8]) -> Option<Inserted<'_>> {
    let new = laid(bytes)?;
    shaped_under(new.tail, new.extents(), &mut Vec::new()).then_some(new)
}

/// The decoded entry must satisfy [`apart`]. The trailing eight bytes must encode a little-endian `place` in `1..LOCATOR_START_LIMIT` outside the entry's extent.
fn placed(bytes: &[u8]) -> Option<Inserted<'_>> {
    let (body, place) = bytes.split_last_chunk::<8>()?;
    let new = laid(body)?;
    let mut extents = new.extents();
    let (Some(extent), None) = (extents.next(), extents.next()) else {
        return None;
    };
    let place = u64::from_le_bytes(*place);
    let named = set_apart(extent, new.tail) && names_apart(extent, place);
    let place = Some(place);
    named.then_some(Inserted { place, ..new })
}

fn names_apart(extent: u64, place: u64) -> bool {
    let (start, end) = span(extent);
    (1..LOCATOR_START_LIMIT).contains(&place) && !(start..end).contains(&place)
}

fn laid(bytes: &[u8]) -> Option<Inserted<'_>> {
    let count = usize::from(u16_at(bytes.get(..INSERT_FIXED)?, 70));
    let identity = (bytes.len() == INSERT_FIXED + 8 * count).then(|| identity(bytes))?;
    let new = Inserted {
        identity,
        deadline_ns: u64_at(bytes, 56),
        lifetime_ms: u32_at(bytes, 64),
        tail: u16_at(bytes, 68),
        place: None,
        words: bytes[INSERT_FIXED..].as_chunks::<8>().0,
    };
    Some(new)
}

pub fn moved(bytes: &[u8]) -> Option<Move> {
    let bytes: &[u8; MOVE_LEN] = bytes.try_into().ok()?;
    let [from, to] = [56, 64].map(|at| u64_at(bytes, at));
    let units = 1..LOCATOR_START_LIMIT;
    (units.contains(&from) && units.contains(&to)).then(|| Move {
        identity: identity(bytes),
        from,
        to,
    })
}

pub fn apart(entry: &CaptureEntry) -> bool {
    let [extent] = entry.extents[..] else {
        return false;
    };
    set_apart(extent, entry.tail)
}

fn set_apart(extent: u64, tail: u16) -> bool {
    super::load_guard::direct(extent) && apart_in_bounds(1, tail)
}

const _: () = assert!(DIRECT_UNITS < 128, "a span's length takes seven bits");

/// Whether `entry` passes the load guard's per-entry check with positive, direct and pairwise disjoint extents.
#[cfg(test)]
pub fn shaped(entry: &CaptureEntry) -> bool {
    shaped_in(entry, &mut Vec::new())
}

/// Like [`shaped`], using reusable scratch space in `sorted`: every call leaves it empty and keeps its capacity. The
/// call allocates only when the spans need the sort and the entry's extent count exceeds that capacity.
pub fn shaped_in(entry: &CaptureEntry, sorted: &mut Vec<u64>) -> bool {
    shaped_under(entry.tail, entry.extents.iter().copied(), sorted)
}

fn shaped_under(
    tail: u16,
    extents: impl ExactSizeIterator<Item = u64> + Clone,
    sorted: &mut Vec<u64>,
) -> bool {
    sorted.clear();
    let spans = || extents.clone().map(span);
    if !entry_in_bounds(extents.len(), tail) || !extents.clone().all(super::load_guard::direct) {
        return false;
    }
    // Spans each ending by the next one's start are disjoint as they lie; others sort first, as `start << 7 | length`.
    if !spans().zip(spans().skip(1)).all(|(a, b)| a.1 <= b.0) {
        sorted.extend(spans().map(|(start, end)| start << 7 | (end - start)));
        sorted.sort_unstable();
    }
    let apart = |pair: &[u64]| (pair[0] >> 7) + (pair[0] & 127) <= pair[1] >> 7;
    let disjoint = sorted.windows(2).all(apart);
    sorted.clear();
    disjoint
}

/// The units `[start, end)` extent `bits` covers.
pub fn span(bits: u64) -> (u64, u64) {
    let extent = ExtentLocator::from_bits(bits);
    let start = extent.start_unit();
    (start, start.saturating_add(u64::from(extent.len_units())))
}

/// Packs records into block payloads in push order; a payload seals once a part cannot hold one more body byte.
#[derive(Debug)]
pub struct Packer {
    write: BlockWrite,
    /// The open payload, empty until a part opens it, and the sealed payloads, oldest first.
    pub(super) open: Vec<u8>,
    pub(super) sealed: std::collections::VecDeque<Vec<u8>>,
    /// The emptied payloads of written blocks, whose allocations later payloads take. A payload is allocated only
    /// while none waits here, so the payloads in circulation number at most the blocks that wait unwritten at once
    /// and the open one.
    spares: Vec<Vec<u8>>,
    /// Where a body that spans blocks is built before its parts take it.
    spill: Vec<u8>,
}

/// The payload bytes of one block: the unit less the header of a one-chunk record.
const ROOM: usize = UNIT_LEN - header_bytes(UNIT_LEN as u64, UNIT_LEN as u64) as usize;

// A payload of `ROOM` bytes takes the header `ROOM` was derived from, so the two fill the unit.
const _: () = assert!(header_bytes(ROOM as u64, UNIT_LEN as u64) as usize + ROOM == UNIT_LEN);

// Each part needs `PART_HEADER` bytes and at least one body byte, so a payload holds at most 255 parts and the
// count fits in `COUNT_AT`. `COMMAND_AT` stores the distance.
const _: () = assert!((ROOM - PARTS_AT) / (PART_HEADER + 1) <= u8::MAX as usize);
const _: () = assert!(COMMAND_AT == COUNT_AT + 1 && PARTS_AT == COMMAND_AT + 1);
const _: () = assert!(COMMAND_BLOCKS <= COMMAND_BLOCKS_READ);
const _: () = assert!(COMMAND_BLOCKS_READ <= u8::MAX as u64 + 1);

const SECTORED_ROOM: usize = sector::room(header_bytes(UNIT_LEN as u64, UNIT_LEN as u64) as usize);

/// The payload bytes of one block.
pub const fn room() -> usize {
    ROOM
}

/// Returns the maximum number of REMOVE records that can end in one block without runs. A block of runs holds up to
/// `packed::most_records`.
pub const fn removes_a_block() -> u64 {
    ends_a_block(REMOVE_LEN)
}

const fn ends_a_block(body: usize) -> u64 {
    (1 + (ROOM - PARTS_AT - PART_HEADER - 1) / (PART_HEADER + body)) as u64
}

pub const fn removals_written_a_block(short: bool) -> u64 {
    match short {
        true => ends_a_block(SHORT_LEN),
        false => removes_a_block(),
    }
}

/// The payload bytes of one block under `write`.
pub const fn room_under(write: BlockWrite) -> usize {
    match write {
        BlockWrite::Atomic => ROOM,
        BlockWrite::Sealed => SECTORED_ROOM,
    }
}

impl Default for Packer {
    fn default() -> Self {
        Self::under(BlockWrite::Atomic)
    }
}

impl Packer {
    pub fn under(write: BlockWrite) -> Self {
        Self {
            write,
            open: Vec::new(),
            sealed: std::collections::VecDeque::new(),
            spares: Vec::new(),
            spill: Vec::new(),
        }
    }

    pub(super) fn write(&self) -> BlockWrite {
        self.write
    }

    pub(super) fn empty(&self) -> bool {
        self.open.is_empty() && self.sealed.is_empty()
    }

    /// The body bytes a part opened in a payload of `open` bytes holds, at least one; `None` when the payload has
    /// room for no body byte after a part header and seals first.
    fn part_room(room: usize, open: usize) -> Option<usize> {
        let free = room - open.max(PARTS_AT);
        (free > PART_HEADER).then(|| free - PART_HEADER)
    }

    /// Where a body of `len` bytes would land if pushed onto an open payload of `open` bytes: its last part lies
    /// `last` blocks after that block, in `parts` parts; `None` when the parts exceed `u16::MAX`. A body of more
    /// than one part fills the first part's block, and every later part opens the next one.
    pub fn plan(write: BlockWrite, open: usize, len: usize) -> Option<(usize, u16)> {
        let room = room_under(write);
        let part_room = room - PARTS_AT - PART_HEADER;
        let (sealed, first) = match Self::part_room(room, open) {
            Some(first) => (0, first),
            None => (1, part_room),
        };
        let later = len.saturating_sub(first).div_ceil(part_room);
        Some((sealed + later, u16::try_from(1 + later).ok()?))
    }

    pub fn widest(write: BlockWrite) -> usize {
        let last = |open| {
            let planned = Self::plan(write, open, BODY_LIMIT);
            planned
                .expect("a body of BODY_LIMIT bytes fits u16::MAX parts")
                .0
        };
        (0..=room_under(write)).map(last).fold(0, usize::max)
    }

    /// Appends a record of kind `kind` as sequence `seq`, sealing full blocks as its parts fill them; `fill` appends
    /// the record's `len` body bytes.
    pub fn push(&mut self, seq: u64, (kind, len): (u8, usize), fill: impl FnOnce(&mut Vec<u8>)) {
        let room = room_under(self.write);
        let planned = Self::plan(self.write, self.open.len(), len);
        let (_, count) = planned.expect("a body of at most u16::MAX extents fits u16::MAX parts");
        let first = self.part(seq, kind, (0, count));
        if count == 1 {
            // The whole body lands after its one part's header.
            fill(&mut self.open);
            self.close(first);
        } else {
            // A body that spans blocks is built once in the spill buffer and dealt out to its parts: the first
            // fills its block and each later one opens the next.
            let mut body = std::mem::take(&mut self.spill);
            body.clear();
            fill(&mut body);
            let (head, rest) = body.split_at(room - self.open.len());
            self.open.extend_from_slice(head);
            self.close(first);
            for (index, part) in (1..count).zip(rest.chunks(room - PARTS_AT - PART_HEADER)) {
                let at = self.part(seq, kind, (index, count));
                self.open.extend_from_slice(part);
                self.close(at);
            }
            self.spill = body;
        }
        if Self::part_room(room, self.open.len()).is_none() {
            self.seal();
        }
    }

    /// Opens part `index` of the `count` parts of record `seq` and returns its header's offset: seals a payload
    /// with room for no body byte, starts an empty payload at `seq`, and writes the part's header with a zero
    /// length, which [`close`](Self::close) fills in.
    fn part(&mut self, seq: u64, kind: u8, (index, count): (u16, u16)) -> usize {
        if Self::part_room(room_under(self.write), self.open.len()).is_none() {
            self.seal();
        }
        if self.open.is_empty() {
            self.open = self.spares.pop().unwrap_or_default();
            self.open.reserve_exact(room_under(self.write));
            self.open.extend_from_slice(&seq.to_le_bytes());
            self.open.extend_from_slice(&[0; PARTS_AT - COUNT_AT]);
        }
        let at = self.open.len();
        // The kind byte, a zero byte, the length, the sequence, the index and the count.
        let places = u128::from(seq) << 32 | u128::from(index) << 96 | u128::from(count) << 112;
        self.open
            .extend_from_slice(&(u128::from(kind) | places).to_le_bytes());
        at
    }

    /// Closes the part whose header lies at `at`: stores its body length and counts it in the payload's part count.
    fn close(&mut self, at: usize) {
        let take = (self.open.len() - at - PART_HEADER) as u16;
        self.open[at + 2..at + 4].copy_from_slice(&take.to_le_bytes());
        self.open[COUNT_AT] += 1;
    }

    /// Closes the open payload when it holds a part.
    pub fn seal(&mut self) {
        if !self.open.is_empty() {
            self.open.resize(room_under(self.write), 0);
            self.sealed.push_back(std::mem::take(&mut self.open));
        }
    }

    /// Takes back the payload of a block whose write persisted: its allocation serves a later payload.
    pub fn recycle(&mut self, mut payload: Vec<u8>) {
        payload.clear();
        self.spares.push(payload);
    }
}

/// Writes `distance` into `payload`, which [`Packer`] sealed: the block's LSN less the first LSN of the write
/// command that carries it (BLOCK-NAMES-COMMAND).
///
/// # Panics
///
/// `name` panics if `distance >= COMMAND_BLOCKS` or `payload.len() <= COMMAND_AT`.
pub fn name(payload: &mut [u8], distance: u64) {
    assert!(distance < COMMAND_BLOCKS, "a command holds its blocks");
    payload[COMMAND_AT] = distance as u8;
}

/// Writes into `payload` a `distance` that a decode admitted, at the byte [`name`] writes.
///
/// # Panics
///
/// `restate` panics if `distance >= COMMAND_BLOCKS_READ` or `payload.len() <= COMMAND_AT`.
#[cfg(any(test, fuzzing))]
pub fn restate(payload: &mut [u8], distance: u64) {
    assert!(
        distance < COMMAND_BLOCKS_READ,
        "a decode admits the distance"
    );
    payload[COMMAND_AT] = distance as u8;
}

/// The first eight bytes of `payload` encode the sequence number of the record whose part begins the payload.
pub fn first_seq(payload: &[u8]) -> Option<u64> {
    let seq = payload.first_chunk::<COUNT_AT>()?;
    Some(u64::from_le_bytes(*seq))
}

// The unit header and `COMMAND_AT` place the distance byte in the first sector.
const _: () =
    assert!(header_bytes(UNIT_LEN as u64, UNIT_LEN as u64) as usize + COMMAND_AT < sector::SECTOR);

/// Returns the first LSN of the block's write command: `lsn` less the distance stored in `unit`, saturating at
/// zero (BLOCK-NAMES-COMMAND). Returns `lsn` if `unit` ends before that byte.
pub fn command(lsn: u64, unit: &[u8]) -> u64 {
    let (_, layout) = layout();
    let distance = unit.get(layout.header_bytes() + COMMAND_AT);
    lsn.saturating_sub(distance.map_or(0, |&distance| u64::from(distance)))
}

/// Encodes block `block` with payload `payload`, which [`Packer`] sealed, into `unit`: the payload after the
/// header's bytes, zeros after a payload short of the unit's room, and the header, whose chunk checksum covers
/// both, in the unit's first bytes, so the call writes every byte of the unit.
pub fn seal_into(crc: Crc32c, block: Block, payload: &[u8], unit: &mut [u8; UNIT_LEN]) {
    let (_, layout) = layout();
    let body = &mut unit[layout.header_bytes()..];
    body[..payload.len()].copy_from_slice(payload);
    body[payload.len()..].fill(0);
    let (identity, first) = (block.identity(), ExtentPosition::FIRST);
    encode_header(crc, &layout, &identity, first, &mut unit[..]).expect("a unit holds its block");
}

/// Encodes `block` and `payload` into `unit`. Under `Atomic`, [`seal_into`] encodes them. Under `Sealed`, `seal_under`
/// spreads the payload across sectors, stamps each sector after the first with `block.write()`, and encodes the header
/// with `block.sectored()` as its identity.
///
/// # Panics
///
/// `seal_under` panics if `payload.len()` exceeds [`room`] under `Atomic` or [`room_under`]`(BlockWrite::Sealed)` under
/// `Sealed`.
pub fn seal_under(
    crc: Crc32c,
    write: BlockWrite,
    block: Block,
    payload: &[u8],
    unit: &mut [u8; UNIT_LEN],
) {
    if write == BlockWrite::Atomic {
        return seal_into(crc, block, payload, unit);
    }
    assert!(
        payload.len() <= SECTORED_ROOM,
        "a sealed block holds its payload"
    );
    let (_, layout) = layout();
    let body = &mut unit[layout.header_bytes()..];
    body[..payload.len()].copy_from_slice(payload);
    body[payload.len()..].fill(0);
    sector::spread(unit);
    sector::stamp(unit, block.write());
    let (identity, first) = (block.sectored(), ExtentPosition::FIRST);
    encode_header(crc, &layout, &identity, first, &mut unit[..]).expect("a unit holds its block");
}

/// The unit bytes of block `block` with payload `payload`, which [`Packer`] sealed.
#[cfg(test)]
pub fn seal(crc: Crc32c, block: Block, payload: &[u8]) -> Box<[u8; UNIT_LEN]> {
    let mut unit = Box::new([0; UNIT_LEN]);
    seal_into(crc, block, payload, &mut unit);
    unit
}

/// The cause of a hole in a suffix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockHole {
    /// The record header failed: magic, crc, or an identity of another LSN, session or shard.
    Header(HeaderMismatch),
    /// The payload's chunk crc differs from the header's.
    Chunk,
    /// The parts are malformed: a count, length, index or sequence out of place, a nonzero trailing byte, or a record
    /// that is not exactly one body of its kind.
    Content,
    /// The device could not read the unit, or the bytes are not a whole unit.
    Unread,
    Closed,
}

/// A part's header: its record's kind byte and sequence, and the part's index among the record's `count` parts.
/// `run` holds the values that the record takes from its run, `None` for a record outside every run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Head {
    pub kind: u8,
    pub seq: u64,
    pub index: u16,
    pub count: u16,
    pub run: Option<Run>,
}

/// A part: its header and its body, which lies in the block's bytes.
pub type Part<'a> = (Head, &'a [u8]);

/// The parts of a valid block, in order; the first part's sequence is the block's first sequence.
pub type Decoded<'a> = Vec<Part<'a>>;

/// Decodes `bytes` as block `expected` for a reader of session `reader`, into the storage of `parts`.
///
/// # Errors
///
/// `Unread` for bytes of another length, `Header` for a failed identity, then `Chunk`, then `Content` unless at
/// least one part lies inside the payload, each is well formed and continues the one before it or opens the next
/// sequence, an unfinished last part reaches the payload's end, and the bytes after the last part are zero.
/// `decode` also returns `Content` if the stored distance is at least [`COMMAND_BLOCKS_READ`] or exceeds the block's
/// LSN.
///
/// A pad decodes to an empty part list.
pub fn decode<'a>(
    crc: Crc32c,
    expected: Block,
    reader: u64,
    bytes: &'a [u8],
    parts: Decoded<'a>,
) -> Result<Decoded<'a>, BlockHole> {
    let (config, layout) = layout();
    if bytes.len() != UNIT_LEN {
        return Err(BlockHole::Unread);
    }
    let header = ExpectedHeader {
        identity: expected.identity(),
        reader,
        position: ExtentPosition::FIRST,
        len_units: 1,
        lengths: Some((0, layout.body_len())),
    };
    #[cfg(test)]
    if super::block::planted(super::block::Plant::MagicAlone)
        && !matches!(
            verify_header(crc, &config, bytes, &header),
            Err(HeaderMismatch::Magic { .. })
        )
    {
        return parts_of(expected, &bytes[layout.header_bytes()..], parts);
    }
    let verified = verify_header(crc, &config, bytes, &header).map_err(BlockHole::Header)?;
    let payload = &bytes[layout.header_bytes()..];
    #[cfg(test)]
    let skips = super::block::planted(super::block::Plant::DeltaSkipsChunk);
    #[cfg(not(test))]
    let skips = false;
    if !skips && crc.checksum(payload) != verified.chunk_crc(0) {
        return Err(BlockHole::Chunk);
    }
    parts_of(expected, payload, parts)
}

/// Decodes `bytes` as block `expected` for a reader of session `reader`. Under `Atomic`, `open` delegates to
/// [`decode`]. Under `Sealed` it checks the header under [`sectored_key`], the chunk crc and the write identity of each
/// sector after the first. Once all checks pass, `open` overwrites the device data in `bytes` with the gathered payload
/// and decodes its parts.
///
/// # Errors
///
/// Under `Atomic`, `open` propagates errors from [`decode`]. Under `Sealed`, it returns `Unread` when
/// `bytes.len() != UNIT_LEN`, `Header` for a failed record header, and `Chunk` for a failed chunk crc or a sector
/// whose write identity differs from `expected.write()`. When decoding the gathered payload, `open` returns `Content`
/// under the same conditions as [`decode`].
pub fn open<'a>(
    crc: Crc32c,
    write: BlockWrite,
    expected: Block,
    reader: u64,
    bytes: &'a mut [u8],
    parts: Decoded<'a>,
) -> Result<Decoded<'a>, BlockHole> {
    if write == BlockWrite::Atomic {
        return decode(crc, expected, reader, bytes, parts);
    }
    let (config, layout) = layout();
    let Ok(unit) = <&mut [u8; UNIT_LEN]>::try_from(bytes) else {
        return Err(BlockHole::Unread);
    };
    let header = ExpectedHeader {
        identity: expected.sectored(),
        reader,
        position: ExtentPosition::FIRST,
        len_units: 1,
        lengths: Some((0, layout.body_len())),
    };
    let verified = verify_header(crc, &config, &unit[..], &header).map_err(BlockHole::Header)?;
    #[cfg(test)]
    let skips = super::block::planted(super::block::Plant::DeltaSkipsChunk);
    #[cfg(not(test))]
    let skips = false;
    if !skips && crc.checksum(&unit[layout.header_bytes()..]) != verified.chunk_crc(0) {
        return Err(BlockHole::Chunk);
    }
    if !sector::stamped(&unit[..], expected.write()) {
        return Err(BlockHole::Chunk);
    }
    sector::gather(unit);
    let unit: &'a [u8; UNIT_LEN] = unit;
    let start = layout.header_bytes();
    parts_of(expected, &unit[start..start + SECTORED_ROOM], parts)
}

/// `verifies` accepts `bytes` when they hold exactly one unit, the record header matches `expected` under `write` for
/// session `reader`, and the chunk crc matches; under `BlockWrite::Sealed` the sector stamps also match
/// `expected.write()`.
pub fn verifies(
    crc: Crc32c,
    write: BlockWrite,
    expected: Block,
    reader: u64,
    bytes: &[u8],
) -> bool {
    let (config, layout) = layout();
    if bytes.len() != UNIT_LEN {
        return false;
    }
    let identity = match write {
        BlockWrite::Atomic => expected.identity(),
        BlockWrite::Sealed => expected.sectored(),
    };
    let header = ExpectedHeader {
        identity,
        reader,
        position: ExtentPosition::FIRST,
        len_units: 1,
        lengths: Some((0, layout.body_len())),
    };
    let Ok(verified) = verify_header(crc, &config, bytes, &header) else {
        return false;
    };
    let chunk = crc.checksum(&bytes[layout.header_bytes()..]) == verified.chunk_crc(0);
    chunk && (write == BlockWrite::Atomic || sector::stamped(bytes, expected.write()))
}

fn parts_of<'a>(
    block: Block,
    payload: &'a [u8],
    mut parts: Decoded<'a>,
) -> Result<Decoded<'a>, BlockHole> {
    let total = usize::from(payload[COUNT_AT]);
    let distance = u64::from(payload[COMMAND_AT]);
    if distance >= COMMAND_BLOCKS_READ || distance > block.lsn {
        return Err(BlockHole::Content);
    }
    parts.clear();
    if total == 0 {
        let marked = payload[..COUNT_AT] == PAD_MARK;
        let empty = payload[PARTS_AT..].iter().all(|&byte| byte == 0);
        return (marked && empty).then_some(parts).ok_or(BlockHole::Content);
    }
    let mut at = PARTS_AT;
    let mut open = false;
    let slice = |from: usize, len: usize| payload.get(from..from + len).ok_or(BlockHole::Content);
    for _ in 0..total {
        let raw = slice(at, PART_HEADER)?;
        let (kind, len) = (raw[0], usize::from(u16_at(raw, 2)));
        let (seq, index, count) = (u64_at(raw, 4), u16_at(raw, 12), u16_at(raw, 14));
        let body = slice(at + PART_HEADER, len)?;
        let framed = (INSERT..=kinds_read()).contains(&kind)
            && (raw[1] == 0 || kind == RUN)
            && index < count
            && len != 0;
        // A block's first part may continue the record of the block before it; every later record opens at index 0.
        let continues = match parts.last() {
            Some((last, _)) => index == 0 && last.seq.checked_add(1) == Some(seq),
            None => seq == u64_at(payload, 0),
        };
        if open || !framed || !continues {
            return Err(BlockHole::Content);
        }
        at += PART_HEADER + len;
        let head = Head {
            kind,
            seq,
            index,
            count,
            run: None,
        };
        if kind == RUN {
            let run = (head, raw[1], body);
            packed::split(run, block.session, &mut parts).ok_or(BlockHole::Content)?;
            continue;
        }
        open = index + 1 < count;
        parts.push((head, body));
    }
    if parts.is_empty() || open && at != payload.len() || payload[at..].iter().any(|&b| b != 0) {
        return Err(BlockHole::Content);
    }
    Ok(parts)
}

/// Regroups parts into records across blocks: [`admit`](Self::admit) owns the continuation rule between blocks, so a
/// record completes only when every part arrived (RECORD-ATOMIC); a suffix's first block opens a record, and after a
/// reset, parts of an unseen record drop.
#[derive(Debug, Default)]
pub struct Assembler {
    /// The latest part's header and the body so far of a record that spans blocks.
    pub(super) open: Option<(Head, Vec<u8>)>,
    last: Option<u64>,
    /// A reset followed a hole, so the next block may open with a part of an unseen record.
    resumed: bool,
}

impl Assembler {
    /// Whether `block`'s first part continues the record or sequence the blocks before it left.
    ///
    /// # Errors
    ///
    /// `Content` when the first part conflicts with the record or sequence established by preceding blocks, or
    /// when a pad meets an open record.
    pub fn admit(&self, block: &Decoded) -> Result<(), BlockHole> {
        let Some((first, _)) = block.first() else {
            return (self.open.is_none())
                .then_some(())
                .ok_or(BlockHole::Content);
        };
        let continues = match (&self.open, self.last) {
            (Some((open, _)), _) => {
                (open.kind, open.seq, open.index + 1, open.count)
                    == (first.kind, first.seq, first.index, first.count)
            }
            (None, Some(last)) => first.index == 0 && last.checked_add(1) == Some(first.seq),
            (None, None) => self.resumed || first.index == 0,
        };
        continues.then_some(()).ok_or(BlockHole::Content)
    }

    /// Feeds the next part of an admitted block and returns the whole body of the record it completes.
    ///
    /// # Errors
    ///
    /// `Content` when the joined body passes the widest body.
    #[inline]
    pub fn feed<'a>(&mut self, (head, body): Part<'a>) -> Result<Option<Cow<'a, [u8]>>, BlockHole> {
        let joined = match self.open.take() {
            Some(open) if open.1.len() + body.len() > BODY_LIMIT => return Err(BlockHole::Content),
            Some((_, open)) => Cow::Owned([&open, body].concat()),
            None if head.index == 0 => Cow::Borrowed(body),
            None => return Ok(None),
        };
        if head.index + 1 < head.count {
            self.open = Some((head, joined.into_owned()));
            return Ok(None);
        }
        self.last = Some(head.seq);
        Ok(Some(joined))
    }

    /// The REMOVE half of an open REPLACE whose first part arrived whole, for the partial-record control.
    #[cfg(test)]
    pub(crate) fn open_removal(&self, own: u64) -> Option<Removed> {
        let (head, open) = self.open.as_ref()?;
        match head.kind {
            REPLACE | REPLACE_PLACED => removal(open.get(..REMOVE_LEN)?).map(|(old, _)| old),
            REPLACE_SHORT => short(open).map(|(old, ..)| old.removed(own)),
            _ => None,
        }
    }

    /// Drops the open record and the sequence after a hole.
    pub fn reset(&mut self) {
        (self.open, self.last, self.resumed) = (None, None, true);
    }
}

pub fn names<'a>(&(head, body): &Part<'a>, own: u64) -> impl Iterator<Item = Name> + use<'a> {
    let whole = |at: usize| {
        let name = body.get(at + 32..at + 48)?;
        Some((u64_at(name, 0), u64_at(name, 8)))
    };
    let named = match head.kind {
        _ if head.index > 0 => [None, None],
        RUN => (head.run.as_ref()).map_or([None, None], |run| packed::names(run, body)),
        REPLACE | REPLACE_PLACED => [whole(0), whole(REMOVE_LEN)],
        REMOVE_SHORT | REPLACE_SHORT => match short(body) {
            Some((old, .., rest)) => [Some(old.removed(own).name), whole(body.len() - rest.len())],
            None => [None, None],
        },
        _ => [whole(0), None],
    };
    named.into_iter().flatten()
}
