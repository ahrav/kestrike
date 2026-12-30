//! A walk derives the crc32c of each DATA fragment's bytes from the running checksum that verifies a read's chunks.
//!
//! The volume passes each run of chunk bytes to [`Walks::fold`]. At payload offsets divisible by [`FRAGMENT_LEN`] and at chunk end, the walk uses successive running checksums to derive the CRC32C of the bytes between cuts. It combines those CRCs in fragment order.
//!
//! - A walk covers the payload bytes of one read operation from one chunk's first byte, in order, and entry `i` of its row is the crc32c of the walk's bytes that lie in fragment `first + i`, where `first` is the fragment holding the walk's first byte.
//! - [`Walks::take`] ends the walk when called. For a verified range starting at `walk.start`, it returns entries for every touched fragment if `range.end == walk.next`. If `range.end < walk.next`, it returns only touched fragments ending at or before `range.end`.

use std::ops::Range;

use super::auth::KeyRing;
use super::data_hash::{Absorbed, DataHash};
use super::datagram::PeerId;
use super::frame::DATA_DIGEST_LEN;
use super::geometry::FRAGMENT_LEN;
use super::hit_walk::{Made, Named};
use crate::storage::{
    ChunkFold, Crc32c, EngineBudget, EngineBudgetExceeded, HitNote, HitResult, ReadOp, RunningCrc,
    ZeroRuns,
};

const FRAGMENT: u64 = FRAGMENT_LEN as u64;

pub(super) type Session = (PeerId, ([u8; 16], [u8; 16]));

#[derive(Clone, Copy)]
struct Walk {
    generation: u64,
    live: bool,
    start: u64,
    next: u64,
    chunk: u64,
    cut: u64,
    at_cut: u32,
    last: RunningCrc,
    session: Option<Session>,
    fresh: bool,
    whole: u64,
}

const BEHIND: usize = 8;

struct Behind {
    op: ReadOp,
    range: Range<u64>,
    session: Option<Session>,
    whole: u64,
    result: HitResult,
}

pub(super) struct Walks {
    behind: Vec<Behind>,
    crc: Crc32c,
    runs: ZeroRuns,
    walks: Box<[Walk]>,
    parts: Box<[u32]>,
    streams: Box<[Absorbed]>,
    digests: Box<[[u8; DATA_DIGEST_LEN]]>,
    fragments: usize,
    tagged: u64,
    summed: u64,
}

pub(super) struct Taken<'w> {
    pub(super) body_crcs: &'w [u32],
    pub(super) digests: &'w [[u8; DATA_DIGEST_LEN]],
    pub(super) whole: u64,
}

impl Walks {
    pub(super) fn charge(read_ops: u32, fragments: usize) -> Option<usize> {
        let slots = read_ops as usize;
        let entry = size_of::<u32>() + DATA_DIGEST_LEN;
        slots
            .checked_mul(size_of::<Walk>() + size_of::<Absorbed>())?
            .checked_add(slots.checked_mul(fragments)?.checked_mul(entry)?)
    }

    pub(super) fn new(crc: Crc32c, read_ops: u32, fragments: usize) -> Self {
        let idle = Walk {
            generation: 0,
            live: false,
            start: 0,
            next: 0,
            chunk: 0,
            cut: 0,
            at_cut: 0,
            last: crc.start(),
            session: None,
            fresh: false,
            whole: 0,
        };
        let slots = read_ops as usize;
        Self {
            behind: Vec::new(),
            crc,
            runs: ZeroRuns::new(),
            walks: vec![idle; slots].into_boxed_slice(),
            parts: vec![0; slots * fragments].into_boxed_slice(),
            streams: (0..slots).map(|_| Absorbed::default()).collect(),
            digests: vec![[0; DATA_DIGEST_LEN]; slots * fragments].into_boxed_slice(),
            fragments,
            tagged: 0,
            summed: 0,
        }
    }

    /// `hashed` returns cumulative byte counts for the keyed data hash and CRC32C, respectively, across calls to [`fold`](Self::fold). Each count saturates at `u64::MAX`.
    pub(super) fn hashed(&self) -> (u64, u64) {
        (self.tagged, self.summed)
    }

    pub(super) fn begin(
        &mut self,
        op: ReadOp,
        at: u64,
        opens: bool,
        session: impl FnOnce() -> Option<Session>,
    ) -> Option<Session> {
        let slot = op.slot as usize;
        let walk = self.walks.get_mut(slot)?;
        let row = &mut self.parts[slot * self.fragments..][..self.fragments];
        let follows = walk.live && walk.generation == op.generation && walk.next == at;
        if !follows {
            let carried =
                (walk.fresh && !walk.live && (walk.generation, walk.next) == (op.generation, at))
                    .then_some(walk.session)
                    .flatten();
            *walk = Walk {
                generation: op.generation,
                live: opens,
                start: at,
                next: at,
                chunk: at,
                cut: at,
                at_cut: 0,
                last: self.crc.start(),
                session: if opens { session() } else { None },
                fresh: at.is_multiple_of(FRAGMENT),
                whole: 0,
            };
            if carried.is_some() && carried == walk.session {
                walk.fresh = true;
            } else {
                self.streams[slot] = Absorbed::default();
            }
        } else if opens && close(walk, row, self.crc, &mut self.runs) {
            (walk.chunk, walk.cut, walk.at_cut) = (at, at, 0);
        }
        walk.session.filter(|_| walk.live)
    }

    pub(super) fn fold(
        &mut self,
        op: ReadOp,
        at: u64,
        bytes: &[u8],
        running: &mut RunningCrc,
        hash: Option<&DataHash>,
    ) {
        let Self {
            crc,
            runs,
            walks,
            parts,
            streams,
            digests,
            fragments,
            tagged,
            summed,
            behind: _,
        } = self;
        *summed = summed.saturating_add(bytes.len() as u64);
        let slot = op.slot as usize;
        let Some(walk) = walks.get_mut(slot) else {
            running.update(bytes);
            return;
        };
        if !(walk.live && walk.generation == op.generation && walk.next == at) {
            walk.live = false;
            walk.fresh = false;
            running.update(bytes);
            return;
        }
        let row = &mut parts[slot * *fragments..][..*fragments];
        let hashed = &mut digests[slot * *fragments..][..*fragments];
        let stream = &mut streams[slot];
        let hash = hash.filter(|_| walk.session.is_some());
        if hash.is_none() {
            walk.session = None;
        }
        let (mut at, mut rest) = (at, bytes);
        while !rest.is_empty() {
            let joint = (at / FRAGMENT + 1) * FRAGMENT;
            let take = rest.len().min((joint - at) as usize);
            match hash {
                Some(hash) => {
                    hash.absorb_and_fold(stream, running, &rest[..take]);
                    *tagged = tagged.saturating_add(take as u64);
                }
                None => running.update(&rest[..take]),
            }
            (at, rest) = (at + take as u64, &rest[take..]);
            if at == joint {
                let upto = (*running).finish();
                let ahead = stretch(walk, upto, joint - walk.cut, *crc, runs);
                if !enter(walk, row, joint, ahead, *crc, runs) {
                    walk.live = false;
                    walk.fresh = false;
                    running.update(rest);
                    return;
                }
                (walk.cut, walk.at_cut) = (joint, upto);
                if let Some(hash) = hash {
                    let digest = hash.finish(stream);
                    let index = (joint / FRAGMENT - 1 - walk.start / FRAGMENT) as usize;
                    if walk.fresh && index < u64::BITS as usize {
                        hashed[index] = digest;
                        walk.whole |= 1 << index;
                    }
                }
                walk.fresh = true;
            }
        }
        (walk.next, walk.last) = (at, *running);
    }

    pub(super) fn seal(&mut self, op: ReadOp, range: &Range<u64>, total: u64, hash: &DataHash) {
        let slot = op.slot as usize;
        let Some(walk) = self.walks.get_mut(slot) else {
            return;
        };
        let ends = walk.live
            && walk.generation == op.generation
            && walk.session.is_some()
            && walk.fresh
            && walk.start == range.start
            && (walk.next, range.end) == (total, total)
            && !total.is_multiple_of(FRAGMENT);
        let index = (total / FRAGMENT).wrapping_sub(walk.start / FRAGMENT) as usize;
        if ends && index < self.fragments.min(u64::BITS as usize) {
            self.digests[slot * self.fragments + index] = hash.finish(&mut self.streams[slot]);
            walk.whole |= 1 << index;
            walk.fresh = false;
        }
    }

    pub(super) fn install(
        &mut self,
        op: ReadOp,
        range: &Range<u64>,
        session: Option<Session>,
        made: Made<'_>,
        whole: u64,
    ) {
        let slot = op.slot as usize;
        let Some(walk) = self.walks.get_mut(slot) else {
            return;
        };
        let count = made.count();
        *walk = Walk {
            generation: op.generation,
            live: count == fragments_of(range) && count <= self.fragments,
            start: range.start,
            next: range.end,
            chunk: range.end,
            cut: range.end,
            at_cut: 0,
            last: self.crc.start(),
            session,
            fresh: false,
            whole,
        };
        self.streams[slot] = Absorbed::default();
        if !walk.live {
            return;
        }
        let row = &mut self.parts[slot * self.fragments..][..count];
        let hashed = &mut self.digests[slot * self.fragments..][..count];
        for (at, (crc, digest)) in row.iter_mut().zip(hashed).enumerate() {
            (*crc, *digest) = (made.crc(at), made.digest(at));
        }
    }

    fn holds_other(&self, op: ReadOp, start: u64) -> bool {
        let walk = self.walks.get(op.slot as usize);
        walk.is_some_and(|walk| {
            walk.live && walk.generation == op.generation && walk.start != start
        })
    }

    pub(super) const fn behind_charge() -> usize {
        BEHIND * size_of::<Behind>()
    }

    pub(super) fn hold_behind(
        &mut self,
        budget: &mut EngineBudget,
    ) -> Result<(), EngineBudgetExceeded> {
        budget.charge(Self::behind_charge())?;
        self.behind = Vec::with_capacity(BEHIND);
        Ok(())
    }

    pub(super) fn forget_behind(&mut self) {
        self.behind.clear();
    }

    pub(super) fn take(
        &mut self,
        op: ReadOp,
        range: &Range<u64>,
        session: Option<Session>,
    ) -> Taken<'_> {
        let next = |held: &Behind| held.op == op && held.range.start == range.start;
        if let Some(at) = self.behind.iter().position(next) {
            let held = self.behind.swap_remove(at);
            let made = Made(&held.result);
            self.install(op, &held.range, held.session, made, held.whole);
        }
        let Self {
            crc,
            runs,
            walks,
            parts,
            digests,
            fragments,
            ..
        } = self;
        let none = Taken {
            body_crcs: &[],
            digests: &[],
            whole: 0,
        };
        let slot = op.slot as usize;
        let Some(walk) = walks.get_mut(slot) else {
            return none;
        };
        let row = &mut parts[slot * *fragments..][..*fragments];
        let held = walk.live
            && walk.generation == op.generation
            && walk.start == range.start
            && range.start < range.end
            && range.end <= walk.next;
        let entered = held && (range.end < walk.next || close(walk, row, *crc, runs));
        walk.live = false;
        walk.fresh &= entered && range.end == walk.next;
        if !entered {
            return none;
        }
        let count = if range.end == walk.next {
            fragments_of(range)
        } else {
            (range.end / FRAGMENT - range.start / FRAGMENT) as usize
        };
        let count = count.min(*fragments);
        let keyed = session.is_some() && walk.session == session;
        let within = if count < u64::BITS as usize {
            (1 << count) - 1
        } else {
            u64::MAX
        };
        Taken {
            body_crcs: &row[..count],
            digests: &digests[slot * *fragments..][..count],
            whole: if keyed { walk.whole & within } else { 0 },
        }
    }
}

/// The fragments that hold a byte of `range`.
fn fragments_of(range: &Range<u64>) -> usize {
    (range.end.div_ceil(FRAGMENT) - range.start / FRAGMENT) as usize
}

fn enter(
    walk: &Walk,
    row: &mut [u32],
    to: u64,
    stretch: u32,
    crc: Crc32c,
    runs: &mut ZeroRuns,
) -> bool {
    let from = walk.cut;
    let index = (from / FRAGMENT - walk.start / FRAGMENT) as usize;
    let Some(entry) = row.get_mut(index) else {
        return false;
    };
    *entry = if from.is_multiple_of(FRAGMENT) || from == walk.start {
        stretch
    } else {
        crc.combine(*entry, &runs.run(crc, to - from), stretch)
    };
    true
}

fn stretch(walk: &Walk, upto: u32, len: u64, crc: Crc32c, runs: &mut ZeroRuns) -> u32 {
    if walk.cut == walk.chunk {
        upto
    } else {
        crc.combine(walk.at_cut, &runs.run(crc, len), upto)
    }
}

fn close(walk: &mut Walk, row: &mut [u32], crc: Crc32c, runs: &mut ZeroRuns) -> bool {
    if walk.next > walk.cut {
        let whole = walk.last.finish();
        let tail = stretch(walk, whole, walk.next - walk.cut, crc, runs);
        walk.live = enter(walk, row, walk.next, tail, crc, runs);
        walk.cut = walk.next;
    }
    walk.live
}

pub(super) struct Lent<'o, S> {
    pub(super) walks: &'o mut Walks,
    pub(super) ring: &'o KeyRing,
    pub(super) endpoint: u32,
    pub(super) session: S,
}

impl<S: Fn(ReadOp) -> Option<Session>> ChunkFold for Lent<'_, S> {
    fn fold(&mut self, op: ReadOp, at: u64, opens: bool, bytes: &[u8], running: &mut RunningCrc) {
        let Self {
            walks,
            ring,
            endpoint,
            session,
        } = self;
        let keyed = walks.begin(op, at, opens, || session(op));
        let folded = keyed.and_then(|(peer, nonces)| {
            ring.with_data_hash(peer, *endpoint, nonces, |hash| {
                walks.fold(op, at, bytes, running, Some(hash))
            })
        });
        if folded.is_none() {
            walks.fold(op, at, bytes, running, None);
        }
    }

    fn note(&mut self, op: ReadOp) -> Option<HitNote> {
        let named = Named {
            session: (self.session)(op),
            endpoint: self.endpoint,
            epoch: self.ring.epoch(),
        };
        Some(named.note())
    }

    fn handed(
        &mut self,
        op: ReadOp,
        range: Range<u64>,
        note: &HitNote,
        result: &HitResult,
        rest: Option<&HitResult>,
    ) {
        let joined = rest.map(|rest| Made(result).joined(Made(rest)));
        let result = joined.as_ref().unwrap_or(result);
        let (named, made) = (Named::of(note), Made(result));
        let current = named.epoch == self.ring.epoch() && made.epoch() == named.epoch;
        let whole = if current { made.whole() } else { 0 };
        if self.walks.holds_other(op, range.start) {
            self.walks.behind.push(Behind {
                op,
                range,
                session: named.session,
                whole,
                result: *result,
            });
        } else {
            self.walks.install(op, &range, named.session, made, whole);
        }
    }

    fn holds_another(&self) -> bool {
        self.walks.behind.len() < self.walks.behind.capacity()
    }
}
