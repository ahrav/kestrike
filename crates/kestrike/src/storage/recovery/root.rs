//! Root blocks and the attach-time choice they decide: the root codec, the probe of one root slot, and the decision over both slots that checks the tenure's session against them and orders its RESET writes.
//!
//! A root's payload, after the block header, holds little-endian the content incarnation, the required journal range as the half-open `[S, D)` with `S` then `D`, the generation's 24-byte clock contract, and the feed's 16-byte authority and `u32` contract reference; the encoder writes zero to the bytes between the feed contract and the block's last eight bytes, and the decoder reads none of them, so a root of this version may hold any bytes there.
//! The header's writer generation and role sequence are the root's generation and root sequence, and roots order by `(generation, root sequence)`.
//! A RESET root under the tenure's session `s` carries generation `s`, root sequence 0, content incarnation `s`, the empty range `[0, 0)`, the clock contract, and the feed contract.
//! The block's last eight bytes hold the root's history generation, the generation of the journal its range names, written as zero when it equals the root's generation; a root whose history generation differs from its generation is a continuation root.
//! The decoder returns the range and the contract bytes as written and admits `S <= D`; `S == D` is empty.

use std::cmp::Ordering;
use std::ops::Range;

use super::super::coverage::FEED_LEN;
use super::super::device::BlockWrite;
use super::super::portable::CONTRACT_LEN;
use super::super::record::Crc32c;
use super::MetadataOutcome;
use super::block::{
    self, Fold, Folded, FormatId, Header, Layout, PAYLOAD, Role, Undecodable, field,
};
use super::layout::{Slot, first_slot};
use super::persisted::Area;
use super::session::Session;
use crate::failover::records::{MAX_ROOT_UNIT, ROOT_UNITS};

/// `ROOT_AREA` measures the root area in bytes from device offset zero.
pub(crate) const ROOT_AREA: usize = (ROOT_UNITS * super::layout::UNIT_BYTES) as usize;

const INCARNATION_AT: usize = PAYLOAD;
const START_AT: usize = PAYLOAD + 8;
const END_AT: usize = PAYLOAD + 16;
const CLOCK_AT: usize = PAYLOAD + 24;
const FEED_AT: usize = CLOCK_AT + CONTRACT_LEN;
const FEED_END: usize = FEED_AT + FEED_LEN;

// `block::seal` writes zero from the head's end to the trailer, so each root field before the history generation ends inside the head.
const _: () = assert!(FEED_END <= block::HEAD);

/// A decoded root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Root {
    pub(crate) generation: u64,
    pub(crate) sequence: u64,
    /// `history` is the generation whose journal blocks the range names: the root's own generation, or an older one for a continuation root.
    pub(crate) history: u64,
    /// The content incarnation: a RESET root writes its generation, [`decode`] refuses one above `history`, and [`decide`] compares it with the other decoded fields when both slots hold one ordinal.
    pub(crate) incarnation: u64,
    /// The required journal range `[S, D)`: `D` is one past the last durable journal block the root requires.
    pub(crate) journal: Range<u64>,
    /// The generation's clock contract, as [`ClockContract::encode`](super::super::portable::ClockContract) wrote it.
    pub(crate) clock: [u8; CONTRACT_LEN],
    /// The feed contract, as [`FeedContract::encode`](super::super::coverage::FeedContract) wrote it.
    pub(crate) feed: [u8; FEED_LEN],
}

impl Root {
    /// The RESET root of generation `generation` under the clock and feed contract bytes: root sequence 0, content incarnation `generation` and the empty journal range.
    pub(crate) fn reset(generation: u64, clock: [u8; CONTRACT_LEN], feed: [u8; FEED_LEN]) -> Self {
        Self {
            generation,
            sequence: 0,
            history: generation,
            incarnation: generation,
            journal: 0..0,
            clock,
            feed,
        }
    }
}

impl Slot {
    /// The slot's block index in the metadata prefix.
    pub(crate) fn block(self) -> u64 {
        match self {
            Self::A => 0,
            Self::B => 1,
        }
    }

    pub(crate) fn other(self) -> Self {
        match self {
            Self::A => Self::B,
            Self::B => Self::A,
        }
    }
}

/// Encodes `root` of format `format` into `block`, the whole block of `slot` under `layout`.
///
/// # Panics
///
/// When `block.len()` differs from `layout.unit` or is shorter than the head and the trailer together.
pub(crate) fn encode(
    crc: Crc32c,
    layout: Layout,
    format: FormatId,
    root: &Root,
    slot: Slot,
    block: &mut [u8],
) {
    let header = fill(format, root, slot, block);
    block::seal(crc, layout, header, block);
}

pub(crate) fn encode_in(
    crc: Crc32c,
    area: &Area,
    format: FormatId,
    root: &Root,
    slot: Slot,
    block: &mut [u8],
) {
    match area.block_write() {
        BlockWrite::Atomic => encode(crc, area.layout(), format, root, slot, block),
        BlockWrite::Sealed => {
            let header = fill(format, root, slot, block);
            block::seal_sectored(crc, area.layout(), header, block);
        }
    }
}

fn fill(format: FormatId, root: &Root, slot: Slot, block: &mut [u8]) -> Header {
    block[PAYLOAD..block::HEAD].fill(0);
    block[INCARNATION_AT..START_AT].copy_from_slice(&root.incarnation.to_le_bytes());
    block[START_AT..END_AT].copy_from_slice(&root.journal.start.to_le_bytes());
    block[END_AT..CLOCK_AT].copy_from_slice(&root.journal.end.to_le_bytes());
    block[CLOCK_AT..FEED_AT].copy_from_slice(&root.clock);
    block[FEED_AT..FEED_END].copy_from_slice(&root.feed);
    let history = if root.history == root.generation {
        0
    } else {
        root.history
    };
    let end = block.len();
    block[end - block::TRAILER..].copy_from_slice(&history.to_le_bytes());
    Header {
        role: Role::Root,
        format,
        generation: root.generation,
        sequence: root.sequence,
        index: slot.block(),
    }
}

/// Decodes the root `block` holds at `slot` under `layout`, with its format ID.
///
/// # Errors
///
/// `decode` propagates errors from [`block::open`] and returns `Invalid` when the range's start exceeds its end, the stored history generation is nonzero and either equals or exceeds `generation` or accompanies a nonzero `sequence`, or `incarnation` exceeds `history`. A stored history generation of zero represents `generation`.
pub(crate) fn decode(
    crc: Crc32c,
    layout: Layout,
    block: &[u8],
    slot: Slot,
) -> Result<(FormatId, Root), Undecodable> {
    let opened = block::open(crc, layout, block, Role::Root, slot.block())?;
    fields(block, opened)
}

#[cfg(test)]
pub(crate) fn decode_written(
    crc: Crc32c,
    layout: Layout,
    block: &[u8],
    slot: Slot,
) -> Result<(FormatId, Root), Undecodable> {
    decode_sectored(crc, layout, block, slot)
}

fn decode_sectored(
    crc: Crc32c,
    layout: Layout,
    block: &[u8],
    slot: Slot,
) -> Result<(FormatId, Root), Undecodable> {
    let opened = block::open_sectored(crc, layout, block, Role::Root, slot.block())?;
    fields(block, opened)
}

/// The caller passes the format ID, generation and sequence that `block`'s header check returned. `fields` returns `Invalid` for each payload error [`decode`] documents.
pub(super) fn fields(
    block: &[u8],
    (format, generation, sequence): (FormatId, u64, u64),
) -> Result<(FormatId, Root), Undecodable> {
    let journal =
        u64::from_le_bytes(field(block, START_AT))..u64::from_le_bytes(field(block, END_AT));
    let stored = u64::from_le_bytes(field(block, block.len() - block::TRAILER));
    let history = if stored == 0 { generation } else { stored };
    let incarnation = u64::from_le_bytes(field(block, INCARNATION_AT));
    if journal.start > journal.end
        || (stored != 0 && (stored >= generation || sequence != 0))
        || incarnation > history
    {
        return Err(Undecodable::Invalid);
    }
    let root = Root {
        generation,
        sequence,
        history,
        incarnation,
        journal,
        clock: field(block, CLOCK_AT),
        feed: field(block, FEED_AT),
    };
    Ok((format, root))
}

/// What [`probe`] and [`Wide::feed`] return: the slot's decode, or the wider read that decides it.
#[derive(Debug)]
pub(crate) enum Probe {
    Decoded(Result<(FormatId, Root), Undecodable>),
    Read(Wide),
}

/// A probe's read of a root that records a longer unit, one area block at a time ([`probe`]).
#[derive(Debug)]
pub(crate) struct Wide {
    /// The fold in progress; `None` while the next read is the first block of a slot B candidate, whose fold [`Wide::feed`] begins. Slot A's longer read holds the fold [`probe`] began over its first block.
    fold: Option<Fold>,
    /// The area block the next read takes.
    next: u64,
}

impl Wide {
    /// A slot B candidate at area block `block`. [`feed`](Self::feed) uses its `area` argument to check the candidate's first block.
    pub(crate) fn candidate(block: u64) -> Self {
        Self {
            fold: None,
            next: block,
        }
    }

    /// The area block the next read takes.
    pub(crate) fn block(&self) -> u64 {
        self.next
    }

    /// The unit the root being folded records, once its first block was read.
    pub(crate) fn unit(&self) -> Option<u32> {
        self.fold.as_ref().map(Fold::unit)
    }

    /// The caller supplies `area.layout().unit` bytes from [`block`](Self::block) in `area`. A candidate's first block must record its byte offset (`block * area.layout().unit`) as its unit. `feed` returns `Probe::Decoded(Err(Undecodable::Invalid))` if that offset exceeds `u32::MAX`, if [`Fold::begin`] returns `None` for the block, or if the crc over the whole root fails.
    ///
    /// # Panics
    ///
    /// `feed` panics if `bytes.len()` differs from `area.layout().unit`. For the first block, `feed` checks the length before reading the header. For a continuation, [`Fold::piece`] panics first if the length differs from the first block's length.
    pub(crate) fn feed(self, crc: Crc32c, area: &Area, bytes: &[u8]) -> Probe {
        let folded = match self.fold {
            Some(fold) => {
                let folded = fold.piece(bytes);
                assert_eq!(
                    bytes.len(),
                    area.layout().unit as usize,
                    "a continuation is one area unit: block {}",
                    self.next
                );
                folded
            }
            None => {
                assert_eq!(
                    bytes.len(),
                    area.layout().unit as usize,
                    "a first block is one area unit: candidate block {}",
                    self.next
                );
                let unit = (self.next.checked_mul(u64::from(area.layout().unit)))
                    .and_then(|offset| u32::try_from(offset).ok());
                let begun = unit.and_then(|unit| {
                    Fold::begin(crc, area.layout(), bytes, Role::Root, Some(unit))
                });
                begun.map_or(Folded::Whole(Undecodable::Invalid), Folded::More)
            }
        };
        match folded {
            Folded::More(fold) => Probe::Read(Self {
                fold: Some(fold),
                next: self.next + 1,
            }),
            Folded::Whole(verdict) => Probe::Decoded(Err(verdict)),
        }
    }
}

/// A sealed cold bootstrap reads the candidate slot B blocks in ascending order before writing a RESET or returning `Unformatted`. When both nominal slots are invalid, the label differs from `Labeled::Shared` and slot A holds no whole root at a longer unit, a sealed warm bootstrap reads the same blocks in the same order before returning [`warm_gate_under`]'s outcome. Under `Labeled::Committed` both bootstraps also read them behind a nominal pair that is refused `OtherDevice`. A layout with unit `n * area.layout().unit` places slot B at area block `n`. The longer layouts of at most [`MAX_ROOT_UNIT`] bytes give each `n` from 2 on. `torn` is the `n` of the unit that slot A's header recorded when its wider read completed with a failed crc32c; above [`MAX_ROOT_UNIT`] it adds that older layout's slot B as the last candidate.
/// On atomic areas, slot B candidates include every area block numbered 2 or higher whose starting byte offset is less than [`ROOT_AREA`].
pub(crate) fn candidates(area: &Area, torn: Option<u64>) -> impl Iterator<Item = u64> + use<> {
    let unit = u64::from(area.layout().unit);
    let longer = match area.block_write() {
        BlockWrite::Sealed => 2..=MAX_ROOT_UNIT / unit,
        BlockWrite::Atomic => 2..=(ROOT_AREA as u64).div_ceil(unit) - 1,
    };
    let older = torn.filter(|block| !longer.contains(block));
    longer.chain(older)
}

/// The result of [`elsewhere`] over the root positions it walked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Elsewhere {
    Clear,
    /// A read gap leaves a root possible at a walked position.
    Unread,
    Found(Slot, Result<FormatId, Undecodable>),
}

/// `elsewhere` checks root slots whose first piece fits entirely in `read` and whose exclusive end exceeds `from`:
/// each slot of every other layout, and nominal slot `n` of the area's own layout when `own_slots[n]` is set.
/// `read` covers the root-area prefix, and bit `n` of `pieces` is set when a read returned piece
/// `n` of [`UNIT_BYTES`](super::layout::UNIT_BYTES) bytes. `elsewhere` skips a slot of another layout when
/// [`block::excluded`] rules it out from its read first piece, and any slot when verification of the fully read slot
/// returns `Err(Undecodable::Invalid)`. After header verification succeeds, `Err(Undecodable::Invalid)` from `fields`
/// also excludes the slot. `elsewhere` skips slots whose exclusive end exceeds `read.len()`.
/// The result is [`Elsewhere::Found`] for the first verified slot, else
/// [`Elsewhere::Unread`] when a plausible slot of at most [`MAX_ROOT_UNIT`] bytes has an unread piece, else
/// [`Elsewhere::Clear`]. Under `Labeled::Committed(id)`, a later verified slot takes precedence over a slot whose
/// root has a format ID other than `id`.
///
/// On an atomic area under `Labeled::Pending` or `Labeled::Committed`, `elsewhere` then checks slot A of each atomic
/// layout whose unit is a multiple of [`UNIT_BYTES`](super::layout::UNIT_BYTES) above [`MAX_ROOT_UNIT`] and at most
/// [`ROOT_AREA`]. It verifies such a slot when a read returned each of its pieces and skips it otherwise.
pub(crate) fn elsewhere(
    crc: Crc32c,
    area: &Area,
    (read, pieces): (&[u8], u64),
    from: usize,
    own_slots: [bool; 2],
    label: Labeled,
) -> Elsewhere {
    let unit = super::layout::UNIT_BYTES as usize;
    let whole =
        |at: usize, len: usize| (at / unit..(at + len) / unit).all(|n| pieces >> n & 1 == 1);
    let own = (area.layout().unit as usize, area.block_write());
    let committed = match label {
        Labeled::Committed(id) => Some(id),
        Labeled::Shared | Labeled::Unlabeled | Labeled::Pending(_) => None,
    };
    let longest = match (own.1, label) {
        (BlockWrite::Atomic, Labeled::Pending(_) | Labeled::Committed(_)) => ROOT_AREA,
        _ => MAX_ROOT_UNIT as usize,
    };
    let longer = (MAX_ROOT_UNIT as usize / unit + 1..=longest / unit)
        .map(|n| (Slot::A, n * unit, BlockWrite::Atomic));
    let mut unread = false;
    let mut other = None;
    let found = positions()
        .chain(longer)
        .filter(|&(slot, len, write)| (len, write) != own || own_slots[slot.block() as usize])
        .find_map(|(slot, len, write)| {
            let nominal = (len, write) == own;
            let counts = len <= MAX_ROOT_UNIT as usize;
            let at = slot.block() as usize * len;
            if at + len <= from || at + unit > read.len() {
                return None;
            }
            if !whole(at, unit) {
                unread |= counts;
                return None;
            }
            if !nominal && block::excluded(&read[at..at + unit], len, write) {
                return None;
            }
            let block = read.get(at..at + len)?;
            if !whole(at, len) {
                unread |= counts;
                return None;
            }
            let found = match nominal {
                true => block::judged(crc, block, write, slot.block()),
                false => block::verified(crc, block, write, slot.block()),
            };
            match found.and_then(|opened| fields(block, opened)) {
                Err(Undecodable::Invalid) => None,
                Ok((format, _)) if committed.is_some_and(|id| id != format) => {
                    other.get_or_insert((slot, Ok(format)));
                    None
                }
                Err(_) if nominal && other.is_some() => None,
                found => Some((slot, found.map(|(format, _)| format))),
            }
        });
    match found.or(other) {
        Some((slot, found)) => Elsewhere::Found(slot, found),
        None if unread => Elsewhere::Unread,
        None => Elsewhere::Clear,
    }
}

fn positions() -> impl Iterator<Item = (Slot, usize, BlockWrite)> {
    let unit = super::layout::UNIT_BYTES as usize;
    let atomic = (1..=MAX_ROOT_UNIT as usize / unit).map(move |n| (n * unit, BlockWrite::Atomic));
    std::iter::once((unit, BlockWrite::Sealed))
        .chain(atomic)
        .flat_map(|(len, write)| [Slot::A, Slot::B].map(|slot| (slot, len, write)))
}

/// `damaged` checks complete, non-excluded slots in `read` whose unit or write mode differs from `area`'s. It returns
/// `true` when [`block::judged`] returns `Undecodable::Invalid` for one, or when `fields` refuses one of format ID `id`.
pub(crate) fn damaged(crc: Crc32c, area: &Area, read: &[u8], id: FormatId) -> bool {
    let own = (area.layout().unit as usize, area.block_write());
    positions()
        .filter(|&(_, len, write)| (len, write) != own)
        .any(|(slot, len, write)| {
            let at = slot.block() as usize * len;
            let Some(block) = read.get(at..at + len) else {
                return false;
            };
            if block::excluded(block, len, write) {
                return false;
            }
            match block::judged(crc, block, write, slot.block()) {
                Err(refused) => refused == Undecodable::Invalid,
                Ok(opened) => opened.0 == id && fields(block, opened).is_err(),
            }
        })
}

/// Decodes the root slot `slot` of `area` from `block`, the slot's first area block.
///
/// On a sealed area, `probe` returns `Read` for slot A when `wide` is true, the root magic matches, and [`Fold::begin`] admits the recorded longer unit. The bootstrap computes crc32c over the recorded length, one area block at a time. A match yields the refusal [`Fold::begin`] selected by version and role and directs the slot B read to [`Wide::candidate`]. A mismatch yields `Invalid`; the bootstrap then decodes slot B from its single sealed block. Before writing a RESET or returning `Unformatted`, the bootstrap checks each of [`candidates`] with the same whole-root read: the slot B of each longer layout the root area holds and, after a slot A mismatch under a unit above [`MAX_ROOT_UNIT`], the slot B at the byte that unit names. A verified root yields the refusal from [`beside`].
///
/// Every other slot is decoded on the bytes held: on a sealed area `Unsupported` and `ForeignLayout` read `Invalid` when the crc over the block fails, since a torn sealed root can keep the magic beside damaged version or layout bytes. A block whose every byte is zero reads `Blank`.
pub(crate) fn probe(crc: Crc32c, area: &Area, block: &[u8], slot: Slot, wide: bool) -> Probe {
    #[cfg(test)]
    PROBES.set(PROBES.get() + 1);
    let sealed = area.block_write() == BlockWrite::Sealed;
    if wide
        && sealed
        && slot == Slot::A
        && let Some(fold) = Fold::begin(crc, area.layout(), block, Role::Root, None)
    {
        return Probe::Read(Wide {
            fold: Some(fold),
            next: slot.block() + 1,
        });
    }
    let decoded = match sealed {
        true => decode_sectored(crc, area.layout(), block, slot),
        false => decode(crc, area.layout(), block, slot),
    };
    Probe::Decoded(match decoded {
        Err(Undecodable::Unsupported { .. } | Undecodable::ForeignLayout)
            if sealed && !block::checks(crc, block) =>
        {
            Err(Undecodable::Invalid)
        }
        Err(Undecodable::Invalid) if block::zero(block) => Err(Undecodable::Blank),
        decoded => decoded,
    })
}

/// What a read of one root slot showed: `None` for a read whose terminal reported a failure or a stop, which shows nothing about the slot's contents, else the slot's decode.
pub(crate) type Probed = Option<Result<(FormatId, Root), Undecodable>>;

fn valid(probed: &Probed) -> Option<&(FormatId, Root)> {
    probed.as_ref()?.as_ref().ok()
}

/// `whole` represents a root from another layout at `slot`. If [`validate`] accepts the resulting pair, [`beside`] returns `FormatMismatch`.
pub(crate) fn beside(
    a: &Probed,
    b: &Probed,
    (slot, whole): (Slot, Undecodable),
) -> MetadataOutcome {
    let invalid: Probed = Some(Err(Undecodable::Invalid));
    let peer = [a, b]
        .into_iter()
        .find(|probed| valid(probed).is_some())
        .unwrap_or(&invalid);
    let whole: Probed = Some(Err(whole));
    let (a, b) = match slot {
        Slot::A => (&whole, peer),
        Slot::B => (peer, &whole),
    };
    validate(a, b)
        .err()
        .unwrap_or(MetadataOutcome::FormatMismatch)
}

/// The highest valid root of the pair under `label`, with its slot and format ID. `None` for a pair with no valid root, and for one whose valid roots carry two format IDs, unless a committed label names the higher (STALE-LOWER-ROOT): such a pair leaves open which root this volume's tenures wrote.
pub(crate) fn highest<'p>(
    a: &'p Probed,
    b: &'p Probed,
    label: Labeled,
) -> Option<(Slot, FormatId, &'p Root)> {
    let (a, b) = under(a, b, label, None);
    let slot = match (valid(a), valid(b)) {
        (Some((f, _)), Some((g, _))) if f != g => return None,
        (x, y) => first_slot(ordinal(x.map(|(_, x)| x)), ordinal(y.map(|(_, y)| y))).other(),
    };
    let (format, root) = valid(match slot {
        Slot::A => a,
        Slot::B => b,
    })?;
    Some((slot, *format, root))
}

/// The continuation root of the tenure of `session` over the pair, under the clock and feed contract bytes: the slot beside the [`highest`] root, that root's format ID, history generation and content incarnation, and the empty journal range. `None` where the pair shows no such root, where its generation is at or above `session`, and over a pair that [`validate`] refuses under `label`: a slot that was not read or shows another encoding version or layout, and two roots that tie and differ, whose contradiction the write would destroy.
pub(crate) fn continued(
    a: &Probed,
    b: &Probed,
    label: Labeled,
    session: u64,
    (clock, feed): ([u8; CONTRACT_LEN], [u8; FEED_LEN]),
) -> Option<(Slot, FormatId, Root)> {
    let (kept, format, top) = highest(a, b, label)?;
    let (a, b) = under(a, b, label, None);
    let writes = top.generation < session && validate(a, b).is_ok();
    let root = Root {
        history: top.history,
        incarnation: top.incarnation,
        ..Root::reset(session, clock, feed)
    };
    writes.then_some((kept.other(), format, root))
}

/// The attach's bootstrap after both root slots were probed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Decision {
    /// RESET under the tenure's session `session` and format `format`, writing `first` and then its other slot.
    Reset {
        format: FormatId,
        session: u64,
        first: Slot,
    },
    /// [`validate`] returned `Ok(None)`: each slot decodes `Invalid` or `Blank`.
    Unformatted,
    /// The bootstrap ends with this refusal and writes nothing.
    Refused(MetadataOutcome),
}

/// Decides the bootstrap from the probes of slots A and B, refusing in this order: an unreadable slot, A first; a volume of another format ([`foreign`]); an unsupported version, A first; a recorded layout naming another block length or prefix; two format IDs; tied roots; a valid root at or above `session`.
/// With one valid slot or two, the RESET adopts the highest valid root's format ID, writes under `session`, and writes first to the slot without the highest root, or to A when both hold the same root.
pub(crate) fn decide(a: &Probed, b: &Probed, session: &Session) -> Decision {
    let (format, x, y) = match validate(a, b) {
        Err(outcome) => return Decision::Refused(outcome),
        Ok(None) => return Decision::Unformatted,
        Ok(Some(pair)) => pair,
    };
    let (p, q) = (ordinal(x), ordinal(y));
    let session = session.get();
    if p.into_iter().chain(q).any(|(root, _)| root >= session) {
        return Decision::Refused(MetadataOutcome::StaleSession);
    }
    Decision::Reset {
        format,
        session,
        first: first_slot(p, q),
    }
}

/// FOREIGN-FORMAT: the root pair shows a volume another encoding version formatted when both slots were read, a slot
/// holds a whole root of another version ([`Undecodable::Foreign`]) and neither slot holds a valid root of this
/// version; returns `ForeignFormat` with the first such slot, A first, and its version. An invalid slot and a root of
/// another version whose role byte or crc does not check (a damaged version field) add nothing, so they neither show
/// the other format nor hide it. An unreadable slot shows nothing about its contents, a valid root of this version
/// included, so a pair with one returns `None`. A cold bootstrap checks this after both reads succeeded; a warm
/// bootstrap checks it through [`warm_gate`] before its first slot read.
pub(crate) fn foreign(a: &Probed, b: &Probed) -> Option<MetadataOutcome> {
    if a.is_none() || b.is_none() || valid(a).is_some() || valid(b).is_some() {
        return None;
    }
    [(Slot::A, a), (Slot::B, b)]
        .into_iter()
        .find_map(|(slot, probed)| match probed {
            Some(Err(Undecodable::Foreign { version })) => Some(MetadataOutcome::ForeignFormat {
                slot,
                version: *version,
            }),
            _ => None,
        })
}

/// The refusal of a warm bootstrap's root gate over the probes of slots A and B, `None` for a pair that goes on to
/// the warm load: `ForeignFormat` as [`foreign`] states, and `SlotUnreadable` at the unreadable slot when the other
/// slot holds a whole root of another version. That pair is undecided: the unread slot may hold a valid root of this
/// version, which the format request must not override, or none, over which the warm load must not open the volume.
/// The attach holds, and the next one probes both slots again. An unreadable slot beside any other peer goes on to
/// the load, so a damaged root area alone holds no warm volume.
pub(crate) fn warm_gate(a: &Probed, b: &Probed) -> Option<MetadataOutcome> {
    let whole = |probed: &Probed| matches!(probed, Some(Err(Undecodable::Foreign { .. })));
    match (a, b) {
        (None, other) if whole(other) => Some(MetadataOutcome::SlotUnreadable { slot: Slot::A }),
        (other, None) if whole(other) => Some(MetadataOutcome::SlotUnreadable { slot: Slot::B }),
        _ => foreign(a, b),
    }
}

/// `Labeled` represents a shard record's label state at open. `Reach::Shared` maps to `Labeled::Shared` for any
/// label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Labeled {
    Shared,
    Unlabeled,
    Pending(FormatId),
    Committed(FormatId),
}

/// Ranges after the first use `HeadSlots` to classify the split drive's first two root slots.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeadSlots {
    Zeros,
    Roots(FormatId, Option<FormatId>),
    Own,
    Other,
}

impl HeadSlots {
    pub(crate) fn of(a: &Probed, b: &Probed) -> Self {
        let blank = |probed: &Probed| matches!(probed, Some(Err(Undecodable::Blank)));
        match (a, b, valid(a), valid(b)) {
            (None, _, _, _) | (_, None, _, _) => Self::Other,
            (_, _, Some((x, _)), Some((y, _))) => Self::Roots(*x, Some(*y)),
            (_, _, Some((x, _)), None) | (_, _, None, Some((x, _))) => Self::Roots(*x, None),
            _ if blank(a) && blank(b) => Self::Zeros,
            _ => Self::Other,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Head {
    pub slots: HeadSlots,
    pub(crate) first: Labeled,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Under {
    label: Labeled,
    head: Option<Head>,
}

impl From<Labeled> for Under {
    fn from(label: Labeled) -> Self {
        Self { label, head: None }
    }
}

impl From<(Labeled, Option<Head>)> for Under {
    fn from((label, head): (Labeled, Option<Head>)) -> Self {
        Self { label, head }
    }
}

fn displaced(a: &Probed, b: &Probed, under: Under) -> Option<MetadataOutcome> {
    let Head { slots, first } = under.head?;
    let read = |probed: &Probed| matches!(probed, Some(Err(_)));
    if !(read(a) && read(b)) {
        return None;
    }
    let known = |x: FormatId, y: Option<FormatId>| match first {
        Labeled::Pending(id) | Labeled::Committed(id) => Some(x == id || y == Some(id)),
        Labeled::Shared | Labeled::Unlabeled => None,
    };
    let other = MetadataOutcome::OtherDevice;
    match (under.label, slots) {
        (Labeled::Committed(_), HeadSlots::Zeros) => {
            matches!(first, Labeled::Committed(_)).then_some(MetadataOutcome::BlankDevice)
        }
        (Labeled::Committed(_), HeadSlots::Roots(x, y)) => {
            (known(x, y) == Some(false)).then_some(other)
        }
        (Labeled::Unlabeled | Labeled::Pending(_), HeadSlots::Roots(x, y)) => {
            (known(x, y) != Some(true)).then_some(other)
        }
        (Labeled::Unlabeled | Labeled::Pending(_), HeadSlots::Own) => Some(other),
        _ => None,
    }
}

/// Cold label checks can override a `StaleSession` refusal from [`decide`]; all other refusals take precedence.
pub(crate) fn decide_under(
    a: &Probed,
    b: &Probed,
    session: &Session,
    label: impl Into<Under>,
) -> Decision {
    let headed: Under = label.into();
    let label = headed.label;
    #[cfg(test)]
    if planted(Plant::IgnoreLabel) {
        return decide(a, b, session);
    }
    let (a, b) = under(a, b, label, Some(session));
    let decided = decide(a, b, session);
    let refused = matches!(
        decided,
        Decision::Refused(outcome) if outcome != MetadataOutcome::StaleSession
    );
    if refused {
        return decided;
    }
    if let Some(outcome) = displaced(a, b, headed) {
        return Decision::Refused(outcome);
    }
    match (label, first_format(a, b)) {
        (Labeled::Shared, _) => decided,
        (Labeled::Unlabeled, Some(_)) => Decision::Refused(MetadataOutcome::OtherDevice),
        (Labeled::Pending(id), Some(format)) if format != id => {
            Decision::Refused(MetadataOutcome::OtherDevice)
        }
        (Labeled::Committed(id), format) if format != Some(id) => {
            Decision::Refused(unowned(a, b, id))
        }
        (Labeled::Unlabeled, None) | (Labeled::Pending(_) | Labeled::Committed(_), _) => decided,
    }
}

pub(crate) fn warm_gate_under(
    a: &Probed,
    b: &Probed,
    label: impl Into<Under>,
) -> Option<MetadataOutcome> {
    let headed: Under = label.into();
    let label = headed.label;
    let gated = warm_gate(a, b);
    #[cfg(test)]
    if planted(Plant::IgnoreLabel) {
        return gated;
    }
    if gated.is_some() {
        return gated;
    }
    let id = match label {
        Labeled::Shared => return None,
        Labeled::Unlabeled | Labeled::Pending(_) => {
            return Some(validate(a, b).err().unwrap_or(MetadataOutcome::OtherDevice));
        }
        Labeled::Committed(id) => id,
    };
    let (a, b) = under(a, b, label, None);
    let own = [a, b].map(|probed| valid(probed).map(|(format, _)| *format == id));
    if own.contains(&Some(true)) && !own.contains(&Some(false)) {
        return None;
    }
    Some(match validate(a, b) {
        Err(outcome) if outcome != MetadataOutcome::TiedRoots => outcome,
        _ => displaced(a, b, headed).unwrap_or_else(|| unowned(a, b, id)),
    })
}

pub(crate) fn unowned(a: &Probed, b: &Probed, id: FormatId) -> MetadataOutcome {
    let slots = [(Slot::A, a), (Slot::B, b)];
    let formats = slots.map(|(_, probed)| valid(probed).map(|(format, _)| *format));
    if formats.contains(&Some(id)) {
        return MetadataOutcome::FormatMismatch;
    }
    let excluded = |probed: &Probed| matches!(probed, Some(Ok(_) | Err(Undecodable::Blank)));
    if let Some((slot, _)) = slots.into_iter().find(|(_, probed)| !excluded(probed)) {
        return MetadataOutcome::SlotUnreadable { slot };
    }
    match formats {
        [None, None] => MetadataOutcome::BlankDevice,
        _ => MetadataOutcome::OtherDevice,
    }
}

/// STALE-LOWER-ROOT: `under` returns the root pair that [`decide_under`] and [`warm_gate_under`] judge under `label`.
///
/// Under `Committed`, when both slots hold valid roots, exactly one carries the label's format ID and its
/// `(generation, root sequence)` is strictly greater than the other's, `under` returns `Invalid` for the other
/// slot. [`decide_under`] passes the adjusted pair to [`decide`]. [`warm_gate_under`] checks the adjusted pair
/// after [`warm_gate`] accepts the original pair.
///
/// Under `Shared` with `tenure` set to `Some(session)`, when both slots hold valid roots of two format IDs, each
/// root's generation has `session.generation().get()` in its upper 32 bits and is less than `session.get()`, and
/// the two generations differ, `under` returns `Invalid` for the slot of the lower generation. [`decide_under`]
/// passes its session as `tenure`; [`warm_gate_under`] and [`warm_format`] pass `None`.
///
/// Otherwise, `under` returns `(a, b)`.
fn under<'p>(
    a: &'p Probed,
    b: &'p Probed,
    label: Labeled,
    tenure: Option<&Session>,
) -> (&'p Probed, &'p Probed) {
    const STALE: Probed = Some(Err(Undecodable::Invalid));
    let (Some((f, x)), Some((g, y))) = (valid(a), valid(b)) else {
        return (a, b);
    };
    match (label, tenure) {
        (Labeled::Committed(id), _) => {
            let outranks = |own: &Root, other: &Root| {
                #[cfg(test)]
                if planted(Plant::AnyOrder) {
                    return true;
                }
                ordinal(Some(own)) > ordinal(Some(other))
            };
            match (*f == id, *g == id) {
                (true, false) if outranks(x, y) => (a, &STALE),
                (false, true) if outranks(y, x) => (&STALE, b),
                _ => (a, b),
            }
        }
        (Labeled::Shared, Some(session)) if f != g => {
            let earlier = |root: &Root| {
                root.generation >> 32 == session.generation().get()
                    && root.generation < session.get()
            };
            match x.generation.cmp(&y.generation) {
                _ if !(earlier(x) && earlier(y)) => (a, b),
                Ordering::Greater => (a, &STALE),
                Ordering::Less => (&STALE, b),
                Ordering::Equal => (a, b),
            }
        }
        _ => (a, b),
    }
}

fn first_format(a: &Probed, b: &Probed) -> Option<FormatId> {
    [a, b]
        .into_iter()
        .find_map(|probed| valid(probed).map(|(format, _)| *format))
}

pub(crate) fn warm_format(a: &Probed, b: &Probed, label: Labeled) -> Option<FormatId> {
    let (a, b) = under(a, b, label, None);
    first_format(a, b)
}

/// `StoreLabel` represents the soak store's label state for a shared-reach volume. Under `Unstated`, every valid root
/// passes the ownership check. Under `Unrecorded`, only roots from sessions that [`committed`] recognizes pass
/// the check. Under `Nothing`, every valid root fails it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StoreLabel {
    Unstated,
    Unrecorded,
    Nothing,
    Pending(FormatId),
    Committed(FormatId),
}

/// Whether `root` is a session that the store of `session` committed in an earlier run: the same generation and
/// an even epoch from 2 to below the epoch of `session`.
fn committed(session: u64, root: u64) -> bool {
    let (epoch, own) = (root as u32, session as u32);
    root >> 32 == session >> 32 && epoch.is_multiple_of(2) && (2..own).contains(&epoch)
}

/// Whether `kept` owns every valid root of the pair, or `None` for a pair with no valid root. `Pending` and
/// `Committed` own a root of their format ID.
fn owned(a: &Probed, b: &Probed, session: &Session, kept: StoreLabel) -> Option<bool> {
    let mut roots = [a, b].into_iter().filter_map(valid).peekable();
    let &(first, _) = roots.peek()?;
    Some(roots.all(|(format, root)| match kept {
        StoreLabel::Unstated => true,
        StoreLabel::Unrecorded => format == first && committed(session.get(), root.generation),
        StoreLabel::Nothing => false,
        StoreLabel::Pending(id) | StoreLabel::Committed(id) => *format == id,
    }))
}

/// Applies the store's label to `decided`, the cold decision over the same pair. A refusal other than
/// `StaleSession` stands. A valid root that `kept` does not own yields the refusal of [`validate`] over `(a, b)`,
/// `FormatMismatch` for two format IDs, and `OtherDevice` for a pair that [`validate`] accepts, except that
/// `Unrecorded` keeps a `StaleSession` refusal.
pub(crate) fn decide_kept(
    decided: Decision,
    (a, b): (&Probed, &Probed),
    session: &Session,
    kept: StoreLabel,
) -> Decision {
    let stale = decided == Decision::Refused(MetadataOutcome::StaleSession);
    match (decided, owned(a, b, session, kept)) {
        (Decision::Refused(_), _) if !stale || kept == StoreLabel::Unrecorded => decided,
        (_, Some(false)) => {
            Decision::Refused(validate(a, b).err().unwrap_or(MetadataOutcome::OtherDevice))
        }
        _ => decided,
    }
}

#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Plant {
    IgnoreLabel,
    /// With `AnyOrder` planted, [`under`] treats the committed label's root as higher even when its ordinal ties or falls below the other root's.
    AnyOrder,
}

#[cfg(test)]
thread_local! {
    pub(crate) static PLANT: std::cell::Cell<Option<Plant>> = const { std::cell::Cell::new(None) };
    pub(crate) static PROBES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn planted(plant: Plant) -> bool {
    PLANT.with(std::cell::Cell::get) == Some(plant)
}

/// A root's `(generation, sequence)`, the order that ranks the two slots.
pub(crate) fn ordinal(root: Option<&Root>) -> Option<(u64, u64)> {
    root.map(|root| (root.generation, root.sequence))
}

/// A root pair that passed [`validate`]: the shared format ID and optional valid roots for slots A and B.
pub(crate) type Validated<'p> = (FormatId, Option<&'p Root>, Option<&'p Root>);

/// Validates the probes of slots A and B: returns the shared format ID with each slot's valid root, or `Ok(None)` when each slot decodes `Invalid` or `Blank`; [`decide`] then refuses a valid root at or above the session.
///
/// # Errors
///
/// In this order: `SlotUnreadable` for an unreadable slot, A first; `ForeignFormat` as [`foreign`] states; `Unsupported` for another version, A first, a root of another version beside a valid root included; `FormatMismatch` for a recorded layout naming another block length or prefix, or for two format IDs; `TiedRoots` for two valid roots of equal `(generation, sequence)` that differ in a decoded field.
pub(crate) fn validate<'p>(
    a: &'p Probed,
    b: &'p Probed,
) -> Result<Option<Validated<'p>>, MetadataOutcome> {
    use MetadataOutcome::{FormatMismatch, SlotUnreadable, TiedRoots};
    let slots = [(Slot::A, a), (Slot::B, b)];
    if let Some(&(slot, _)) = slots.iter().find(|(_, probed)| probed.is_none()) {
        return Err(SlotUnreadable { slot });
    }
    if let Some(outcome) = foreign(a, b) {
        return Err(outcome);
    }
    for (slot, probed) in slots {
        if let Some(Err(Undecodable::Unsupported { version } | Undecodable::Foreign { version })) =
            *probed
        {
            return Err(MetadataOutcome::Unsupported { slot, version });
        }
    }
    if slots
        .iter()
        .any(|(_, probed)| matches!(probed, Some(Err(Undecodable::ForeignLayout))))
    {
        return Err(FormatMismatch);
    }
    let (x, y) = (valid(a), valid(b));
    let format = match (x, y) {
        (Some((f, _)), Some((g, _))) if f != g => return Err(FormatMismatch),
        (Some((format, _)), _) | (_, Some((format, _))) => *format,
        (None, None) => return Ok(None),
    };
    let (x, y) = (x.map(|(_, root)| root), y.map(|(_, root)| root));
    if let (Some(r), Some(s)) = (x, y)
        && ordinal(x) == ordinal(y)
        && r != s
    {
        return Err(TiedRoots);
    }
    Ok(Some((format, x, y)))
}
