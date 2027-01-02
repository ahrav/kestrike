//! Runs of packed records in a delta block: the fields that the records of a run share stand once, ahead of them.
//!
//! - A run is a part of kind [`RUN`]. Its part header holds the mask in the byte that is zero in every other part, the
//!   sequence of its first record, index 0 and the count of its records, whose sequences rise by one.
//! - The body opens with the stated part of [`STATED`] bytes: the session (8), the lifetime (4), the tail (2), the
//!   extent's index (2), always 0, and the entry's extent count (2), always 1. These are the fields that [`MASK`]
//!   names, by the bits and in the order of a compact checkpoint unit. The second session (8) follows: that of the
//!   removed objects whose tag holds [`SECOND`], and zero in a run without one.
//! - A record is a tag byte; for a removal the removed object's allocation (8) and, under [`IN_RECORD`], its session
//!   (8); for an insert the row of its entry: key (32), allocation (8), the extent's locator (8), cache version (8) and
//!   deadline (8), then the entry's own lifetime (4) and tail (2) under [`OWN`] and its place (8) under [`PLACED`].
//!   Every field is little-endian.
//! - The tag's low three bits hold the kind: 0 an INSERT, 1 to 3 a REMOVE and 4 to 6 a REPLACE, each three in the order
//!   of [`Cause`]. A removal names its object by allocation and session alone.
//! - WHOLE-RECORD: a record of a run lies in one block, so the block's chunk checksum admits both halves of a REPLACE or
//!   neither.
//! - OWN-SESSION: a run's session is that of its block, which the block's header proves. [`split`] refuses every other
//!   one, ahead of any name that the replay asks for, so no record of a run names an object of a session that neither
//!   its tag nor its block states. Another session, stated or in a record, is that of an earlier tenure, whose objects
//!   this one took over: [`split`] refuses a later one, whose suffix the replay has yet to read.
//! - ONE-FORM: the run states the first session other than its own that a record removes from, and the lifetime and tail
//!   of its first INSERT half. [`split`] and [`halves`] refuse a run that states a value no record takes, a record that
//!   states one of its own ahead of the record that takes the run's, and a record that states a value its run already
//!   states. An object of session 0 is none: such a removal takes a part outside every run.
//! - [`CHECKED`], in the mask and in a tag, marks records that end with a check of their page. A page whose check lies in
//!   the journal has no record header, and no read of this build serves one, so the reader refuses both marks.

use std::num::NonZeroU64;

use super::delta::{
    Cause, Decoded, Halves, Head, Identity, Inserted, Name, PART_HEADER, PARTS_AT, Removed, room,
    u16_at, u32_at, u64_at,
};

/// The kind byte of a run.
pub(crate) const RUN: u8 = 9;

/// The mask of a run: it states the session, the lifetime, the tail, the extent's index and the extent count once.
const MASK: u8 = 0b0111_1001;

/// The bytes of a run's stated part.
pub(super) const STATED: usize = 26;

/// The bytes of a row whose lifetime and tail the run states.
const ROW: usize = 64;

/// The bytes of a lifetime and a tail that a record states itself.
const OWN_LEN: usize = 6;

/// The bytes of the least INSERT of a run.
pub(super) const INSERT_LEN: usize = 1 + ROW;

/// The bytes of the least REMOVE of a run.
pub(super) const REMOVE_LEN: usize = 1 + size_of::<u64>();

/// The most records one block's runs hold: a run of the least REMOVEs that fills the block.
pub(super) const fn most_records() -> usize {
    (room() - PARTS_AT - PART_HEADER - STATED) / REMOVE_LEN
}

/// The tag bits that hold the record's kind.
const KINDS: u8 = 0b111;

/// The tag bits that say where the removed object's session stands: the run's own session where both are clear.
const SESSIONS: u8 = 0b11 << 3;

/// The removed object's session is the run's second session.
const SECOND: u8 = 0b01 << 3;

/// The removed object's session stands in the record.
const IN_RECORD: u8 = 0b10 << 3;

/// The entry's place in a shared page ends the record.
const PLACED: u8 = 1 << 5;

/// The record states its entry's lifetime and tail.
const OWN: u8 = 1 << 6;

/// The record ends with a check of its page.
const CHECKED: u8 = 1 << 7;

/// The bytes of a record by its tag, the tag included; zero for a tag that no record of a run holds.
const LENS: [u8; 256] = {
    let mut lens = [0; 256];
    let mut tag = 0;
    while tag < lens.len() {
        lens[tag] = record_len(tag as u8) as u8;
        tag += 1;
    }
    lens
};

const _: () = assert!(LENS[0] as usize == INSERT_LEN && LENS[1] as usize == REMOVE_LEN);

const fn record_len(tag: u8) -> usize {
    let (kind, session) = (tag & KINDS, tag & SESSIONS);
    let (removes, inserts) = (kind != 0, kind == 0 || kind > 3);
    let refused = kind == KINDS
        || session == SESSIONS
        || tag & CHECKED != 0
        || !removes && session != 0
        || !inserts && tag & (PLACED | OWN) != 0;
    if refused {
        return 0;
    }
    let mut len = 1;
    if removes {
        len += size_of::<u64>();
    }
    if session == IN_RECORD {
        len += size_of::<u64>();
    }
    if inserts {
        len += ROW;
    }
    if tag & OWN != 0 {
        len += OWN_LEN;
    }
    if tag & PLACED != 0 {
        len += size_of::<u64>();
    }
    len
}

/// The values a run states once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Run {
    session: NonZeroU64,
    second: u64,
    lifetime_ms: u32,
    tail: u16,
}

impl Run {
    fn read(stated: &[u8; STATED]) -> Option<Self> {
        let run = Self {
            session: NonZeroU64::new(u64_at(stated, 0))?,
            lifetime_ms: u32_at(stated, 8),
            tail: u16_at(stated, 12),
            second: u64_at(stated, 18),
        };
        let single = (u16_at(stated, 14), u16_at(stated, 16)) == (0, 1);
        (single && run.second != run.session.get()).then_some(run)
    }

    /// The run's session, its second one, and its lifetime and tail.
    #[cfg(any(test, fuzzing))]
    pub fn values(&self) -> (u64, u64, (u32, u16)) {
        let expiry = (self.lifetime_ms, self.tail);
        (self.session.get(), self.second, expiry)
    }

    /// The session a removal of this run takes where its block's own session is meant.
    #[cfg(any(test, fuzzing))]
    pub(super) fn session(&self) -> u64 {
        self.session.get()
    }
}

/// Appends to `parts` one part for each record of the run with part header `head`, mask byte `mask` and body `body` in a
/// block of session `own`, in record order: its head holds the record's own sequence and the run's values, its body the
/// record's bytes.
///
/// Returns `None` for a run that breaks the form; `parts` then holds the records ahead of the break.
pub(super) fn split<'a>(
    (head, mask, body): (Head, u8, &'a [u8]),
    own: u64,
    parts: &mut Decoded<'a>,
) -> Option<()> {
    let (stated, mut rest) = body.split_first_chunk::<STATED>()?;
    let run = Run::read(stated)?;
    if mask != MASK || head.index != 0 || head.count == 0 {
        return None;
    }
    if run.session.get() != own || run.second >= own {
        return None;
    }
    let (mut second, mut expiry) = (false, false);
    parts.reserve(usize::from(head.count).min(rest.len() / REMOVE_LEN));
    for at in 0..head.count {
        let tag = *rest.first()?;
        let len = usize::from(LENS[usize::from(tag)]);
        if len == 0 {
            return None;
        }
        let (record, behind) = rest.split_at_checked(len)?;
        // ONE-FORM: a record states a session or an expiry of its own behind the record that takes the run's.
        if tag & SESSIONS == IN_RECORD {
            let stated = u64_at(record, REMOVE_LEN);
            if !second || stated >= own || [0, run.second].contains(&stated) {
                return None;
            }
        }
        if tag & OWN != 0 && !expiry {
            return None;
        }
        second |= tag & SESSIONS == SECOND;
        expiry |= matches!(tag & KINDS, 0 | 4..) && tag & OWN == 0;
        let seq = head.seq.checked_add(u64::from(at))?;
        let one = Head {
            seq,
            count: 1,
            run: Some(run),
            ..head
        };
        parts.push((one, record));
        rest = behind;
    }
    // ONE-FORM: what the run states, a record takes.
    let taken = second == (run.second != 0) && (expiry || (run.lifetime_ms, run.tail) == (0, 0));
    (rest.is_empty() && taken).then_some(())
}

/// The name of the object that the record of tag `tag` removes, if it removes one, and the record's bytes behind it;
/// `rest` holds the record's bytes behind the tag.
fn removed<'a>(run: &Run, tag: u8, rest: &'a [u8]) -> Option<(Option<Name>, &'a [u8])> {
    if tag & KINDS == 0 {
        return Some((None, rest));
    }
    let (allocation, rest) = rest.split_first_chunk::<8>()?;
    let (session, rest) = match tag & SESSIONS {
        0 => (run.session.get(), rest),
        SECOND => (run.second, rest),
        _ => {
            let (session, rest) = rest.split_first_chunk::<8>()?;
            (u64::from_le_bytes(*session), rest)
        }
    };
    Some((Some((u64::from_le_bytes(*allocation), session)), rest))
}

/// The names of the objects that a record of `run` removes and inserts.
pub(super) fn names(run: &Run, record: &[u8]) -> [Option<Name>; 2] {
    let named = record.split_first();
    let named = named.and_then(|(&tag, rest)| removed(run, tag, rest));
    let Some((gone, row)) = named else {
        return [None, None];
    };
    let new = (row.get(32..40)).map(|allocation| (u64_at(allocation, 0), run.session.get()));
    [gone, new]
}

/// The REMOVE and INSERT halves of a record that [`split`] took from `run`, or `None` for a record that states its run's
/// expiry again or whose entry fails the checks of an INSERT body.
#[inline]
pub(super) fn halves<'a>(run: &Run, record: &'a [u8]) -> Option<Halves<'a>> {
    let (&tag, rest) = record.split_first()?;
    let (gone, row) = removed(run, tag, rest)?;
    let cause = match tag & KINDS {
        1 | 4 => Cause::Evict,
        2 | 5 => Cause::Invalidate,
        _ => Cause::Expire,
    };
    let gone = gone.map(|name| (Removed { name, rest: None }, cause));
    let new = match row {
        [] => None,
        row => Some(inserted(run, tag, row)?),
    };
    Some((gone, new))
}

fn inserted<'a>(run: &Run, tag: u8, row: &'a [u8]) -> Option<Inserted<'a>> {
    let (row, mut rest) = row.split_first_chunk::<ROW>()?;
    let mut expiry = (run.lifetime_ms, run.tail);
    if tag & OWN != 0 {
        let (own, behind) = rest.split_first_chunk::<OWN_LEN>()?;
        let own = (u32_at(own, 0), u16_at(own, 4));
        if own == expiry {
            return None;
        }
        (expiry, rest) = (own, behind);
    }
    let place = match tag & PLACED {
        0 => None,
        _ => Some(u64::from_le_bytes(rest.try_into().ok()?)),
    };
    let identity = Identity {
        key: *row.first_chunk()?,
        allocation: u64_at(row, 32),
        session: run.session.get(),
        version: u64_at(row, 48),
    };
    let (lifetime_ms, tail) = expiry;
    let word = row[40..48].as_chunks::<8>().0;
    Inserted::single(
        identity,
        (u64_at(row, 56), lifetime_ms),
        tail,
        (word, place),
    )
}
