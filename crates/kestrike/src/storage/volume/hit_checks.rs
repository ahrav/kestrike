//! The owner queues hit chunks in the job ring for the checking thread to checksum with CRC32C. A [`Lent`] keeps the read buffer in place while the job is outstanding.

use std::cell::Cell;
use std::marker::PhantomData;
use std::mem::ManuallyDrop;
use std::ops::Range;
use std::sync::atomic::Ordering;

#[cfg(all(test, loom))]
use loom::sync::{
    Arc,
    atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicU64},
};
#[cfg(not(all(test, loom)))]
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicU64},
};

use super::super::geometry::UNIT_BYTES;
use super::super::prefetch::{LINE, hint_read};
use super::super::record::Crc32c;

pub(super) const HAND_LEAST: usize = 4096;
/// `cut` returns `None` for commands shorter than `CUT_LEAST` bytes.
pub(super) const CUT_LEAST: usize = 96 * 1024;
/// `cut` rounds the absolute midpoint to the nearest multiple of `CUT_EDGE` and returns the offset from `at`.
pub const CUT_EDGE: u64 = 8192;

pub const NOTE_WORDS: usize = 6;
/// The words of a result of `count` fragments. The low byte of its first word is `count`.
pub const fn result_words(count: usize) -> usize {
    if count == 0 {
        1
    } else {
        2 + count.div_ceil(2) + 2 * count
    }
}

pub const RESULT_WORDS: usize = result_words(32);
pub type HitNote = [u64; NOTE_WORDS];
pub type HitResult = [u64; RESULT_WORDS];

#[derive(Debug, Clone, Copy)]
pub struct HitChunk<'b> {
    pub note: Option<&'b HitNote>,
    pub at: u64,
    pub total: u64,
    pub part: u32,
    pub parts: u32,
    pub bytes: &'b [u8],
}

pub trait HitFold {
    fn fold(&mut self, chunk: HitChunk<'_>, result: &mut HitResult) -> u32;
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Noted {
    pub(super) note: HitNote,
    pub(super) at: u64,
    pub(super) total: u64,
}

pub(super) struct RawChunk {
    pub(super) base: *const u8,
    pub(super) len: usize,
    pub(super) noted: Option<Noted>,
    pub(super) part: u32,
    pub(super) parts: u32,
}

pub(super) fn hands(range: &Range<usize>) -> bool {
    let unit = UNIT_BYTES as usize;
    range.len() >= HAND_LEAST && range.start / unit != (range.end - 1) / unit
}

pub(super) fn cut(at: u64, len: usize) -> Option<usize> {
    let middle = at + len as u64 / 2;
    let edge = (middle + CUT_EDGE / 2) / CUT_EDGE * CUT_EDGE;
    (len >= CUT_LEAST).then(|| (edge - at) as usize)
}

pub(super) trait Rules {
    const SUM_FIRST: bool;
    const RESULT_FIRST: bool;
    const ONE_JOB: bool;
    const HELD: bool;
}

pub(super) struct Kept;

impl Rules for Kept {
    const SUM_FIRST: bool = true;
    const RESULT_FIRST: bool = true;
    const ONE_JOB: bool = true;
    const HELD: bool = true;
}

#[repr(align(128))]
struct Job {
    base: AtomicPtr<u8>,
    total: AtomicU32,
    first: AtomicU32,
    chunk: AtomicU32,
    noted: AtomicU32,
    done: AtomicU64,
    at: AtomicU64,
    whole: AtomicU64,
    note: [AtomicU64; NOTE_WORDS],
}

#[repr(align(128))]
struct Told(AtomicU64);

struct Ring {
    told: Told,
    ended: AtomicBool,
    order: Box<[AtomicU32]>,
    jobs: Box<[Job]>,
    sums: Box<[AtomicU32]>,
    results: Box<[AtomicU64]>,
    parts: usize,
}

fn parts_of(total: u32, first: u32, chunk: u32) -> u32 {
    if total <= first {
        1
    } else {
        1 + (total - first).div_ceil(chunk)
    }
}

fn span_of(part: u32, total: u32, first: u32, chunk: u32) -> (usize, usize) {
    if part == 0 {
        return (0, first.min(total) as usize);
    }
    let start = first + (part - 1) * chunk;
    (start as usize, chunk.min(total - start) as usize)
}

impl Ring {
    fn new(reads: u32, parts: u32) -> Self {
        let job = || Job {
            base: AtomicPtr::new(std::ptr::null_mut()),
            total: AtomicU32::new(0),
            first: AtomicU32::new(0),
            chunk: AtomicU32::new(0),
            noted: AtomicU32::new(0),
            done: AtomicU64::new(0),
            at: AtomicU64::new(0),
            whole: AtomicU64::new(0),
            note: std::array::from_fn(|_| AtomicU64::new(0)),
        };
        let order = (reads as usize).next_power_of_two();
        Self {
            told: Told(AtomicU64::new(0)),
            ended: AtomicBool::new(false),
            order: (0..order).map(|_| AtomicU32::new(0)).collect(),
            jobs: (0..reads).map(|_| job()).collect(),
            sums: (0..reads as usize * parts as usize)
                .map(|_| AtomicU32::new(0))
                .collect(),
            results: (0..reads as usize * RESULT_WORDS)
                .map(|_| AtomicU64::new(0))
                .collect(),
            parts: parts as usize,
        }
    }
}

pub(super) struct Ticket {
    lane: u16,
    parts: u16,
    slot: u32,
    seq: u64,
    cut: bool,
}

struct Rest {
    ticket: Ticket,
    tail: u32,
}

pub(super) struct Back<'h> {
    pub(super) sums: &'h [AtomicU32],
    pub(super) note: Option<&'h HitNote>,
    result: &'h [AtomicU64],
    rest: Option<&'h [AtomicU64]>,
}

impl Back<'_> {
    pub(super) fn result(&self) -> HitResult {
        read_result(self.result)
    }

    pub(super) fn rest(&self) -> Option<HitResult> {
        self.rest.map(read_result)
    }
}

fn read_result(row: &[AtomicU64]) -> HitResult {
    let mut result = [0; RESULT_WORDS];
    let head = row[0].load(Ordering::Relaxed);
    if let Some(words) = words_under(head) {
        #[cfg(test)]
        count_ring_words(1, words);
        result[0] = head;
        for (word, held) in result[1..words].iter_mut().zip(&row[1..]) {
            *word = held.load(Ordering::Relaxed);
        }
    }
    result
}

/// The words of the result that `head` begins, or `None` for a count past the row.
fn words_under(head: u64) -> Option<usize> {
    let words = result_words(usize::from(head as u8));
    (words <= RESULT_WORDS).then_some(words)
}

#[cfg(test)]
thread_local! {
    static RING_WORDS: Cell<[usize; 3]> = const { Cell::new([0; 3]) };
}

#[cfg(test)]
fn count_ring_words(kind: usize, words: usize) {
    RING_WORDS.with(|counts| {
        let mut each = counts.get();
        each[kind] += words;
        counts.set(each);
    });
}

/// The result words that this thread stored, those it loaded and the job ends it stored since its last call.
#[cfg(test)]
pub(crate) fn take_ring_words() -> [usize; 3] {
    RING_WORDS.with(Cell::take)
}

pub(super) enum Settled<'h> {
    Free,
    Out,
    Back(Back<'h>),
    Ended,
}

struct Lane {
    ring: Arc<Ring>,
    told: u64,
    last: (u32, u64),
    owed: u64,
    uploads: u64,
    free: Vec<u32>,
    notes: Box<[Option<HitNote>]>,
    rests: Box<[Option<Rest>]>,
}

pub(super) struct HitChecks {
    lanes: Box<[Lane]>,
    crc: Crc32c,
    out: u32,
    kept: Box<[(u64, Option<HitNote>)]>,
}

impl Lane {
    fn charge(places: u32, parts: u32) -> Option<usize> {
        let places = places as usize;
        let order = places.checked_next_power_of_two()?;
        let sums = places.checked_mul(parts as usize)?;
        let place = size_of::<Job>()
            + size_of::<u32>()
            + size_of::<Option<HitNote>>()
            + size_of::<Option<Rest>>()
            + RESULT_WORDS * size_of::<AtomicU64>();
        size_of::<Ring>()
            .checked_add(order.checked_mul(size_of::<AtomicU32>())?)?
            .checked_add(places.checked_mul(place)?)?
            .checked_add(sums.checked_mul(size_of::<AtomicU32>())?)
    }

    fn start(places: u32, parts: u32, crc: Crc32c) -> (Self, HitTaker) {
        let ring = Arc::new(Ring::new(places, parts));
        let taker = HitTaker {
            ring: Arc::clone(&ring),
            crc,
            next: 0,
            part: 0,
            result: Box::new([0; RESULT_WORDS]),
        };
        let lane = Self {
            ring,
            told: 0,
            last: (0, 0),
            owed: 0,
            uploads: 0,
            free: (0..places).rev().collect(),
            notes: vec![None; places as usize].into_boxed_slice(),
            rests: (0..places).map(|_| None).collect(),
        };
        (lane, taker)
    }
}

impl HitChecks {
    pub(super) fn charge(threads: usize, places: u32, reads: u32, parts: u32) -> Option<usize> {
        if places == 0 || parts == 0 || parts > u32::from(u16::MAX) {
            return None;
        }
        let threads = u16::try_from(threads).ok().filter(|&count| count > 0)?;
        let share = places.div_ceil(u32::from(threads));
        let lane = size_of::<Lane>().checked_add(Lane::charge(share, parts)?)?;
        let kept = (reads as usize).checked_mul(size_of::<(u64, Option<HitNote>)>())?;
        lane.checked_mul(usize::from(threads))?.checked_add(kept)
    }

    pub(super) fn start(
        threads: usize,
        places: u32,
        reads: u32,
        parts: u32,
        crc: Crc32c,
    ) -> Option<(Self, Vec<HitTaker>)> {
        Self::charge(threads, places, reads, parts)?;
        let share = places.div_ceil(threads as u32);
        let (lanes, takers): (Vec<_>, _) =
            (0..threads).map(|_| Lane::start(share, parts, crc)).unzip();
        let checks = Self {
            lanes: lanes.into_boxed_slice(),
            crc,
            out: 0,
            kept: vec![(0, None); reads as usize].into_boxed_slice(),
        };
        Some((checks, takers))
    }

    pub(super) fn out(&self) -> u32 {
        self.out
    }

    pub(super) fn owed(&self) -> impl Iterator<Item = u64> + '_ {
        self.lanes.iter().map(Lane::owes)
    }

    pub(super) fn uploads_owe(&mut self, owed: impl Iterator<Item = u64>) {
        for (lane, owed) in self.lanes.iter_mut().zip(owed) {
            lane.uploads = owed;
        }
    }

    #[cfg(any(test, feature = "measure"))]
    fn given_back(&self) -> u64 {
        let told: u64 = self.lanes.iter().map(|lane| lane.told).sum();
        told - u64::from(self.out)
    }

    pub(super) fn keep(&mut self, slot: u32, generation: u64, note: Option<HitNote>) {
        if let Some(kept) = self.kept.get_mut(slot as usize) {
            *kept = (generation, note);
        }
    }

    pub(super) fn kept(&self, slot: u32, generation: u64) -> Option<HitNote> {
        let (of, note) = self.kept.get(slot as usize)?;
        note.filter(|_| *of == generation)
    }
}

#[cfg(test)]
impl HitChecks {
    pub(super) fn one(
        places: u32,
        reads: u32,
        parts: u32,
        crc: Crc32c,
    ) -> Option<(Self, HitTaker)> {
        let (checks, mut takers) = Self::start(1, places, reads, parts, crc)?;
        Some((checks, takers.pop()?))
    }
}

impl HitChecks {
    fn hand<R: Rules>(
        &mut self,
        bytes: &[u8],
        first: u32,
        chunk: u32,
        noted: Option<Noted>,
    ) -> Option<Ticket> {
        let count = self.lanes.len();
        let counted = |at: &usize| self.lanes[*at].owed + self.lanes[*at].uploads;
        let owes = |at: &usize| self.lanes[*at].owes() + self.lanes[*at].uploads;
        let mut least = (0..count).min_by_key(counted)?;
        if counted(&least) > 0 {
            least = (0..count).min_by_key(owes)?;
        }
        let ticket = (least..least + count).find_map(|at| {
            let at = at % count;
            self.lanes[at].hand::<R>(at as u16, bytes, first, chunk, noted)
        })?;
        self.out += 1;
        Some(ticket)
    }

    /// `hand_two` checks both lanes with `takes` before it lays either job.
    fn hand_two<R: Rules>(
        &mut self,
        bytes: &[u8],
        first: u32,
        chunk: u32,
        noted: Option<Noted>,
        cut: usize,
    ) -> Option<Ticket> {
        let (head, rest) = bytes.split_at_checked(cut)?;
        if head.is_empty() || rest.is_empty() {
            return None;
        }
        let idle = |lane: &Lane| lane.owes() + lane.uploads == 0 && lane.takes(bytes, first, chunk);
        let mut idle = (0..self.lanes.len()).filter(|&at| idle(&self.lanes[at]));
        let (one, two) = (idle.next()?, idle.next()?);
        let edge = match cut.checked_sub(first as usize) {
            Some(behind) => first as usize + behind.next_multiple_of(chunk as usize),
            None => first as usize,
        };
        let tail = (edge.min(bytes.len()) - cut) as u32;
        let behind = if tail == 0 { chunk } else { tail };
        let later = noted.map(|noted| Noted {
            at: noted.at + cut as u64,
            ..noted
        });
        let mut ticket = self.lanes[one].lay::<R>(one as u16, head, first, chunk, noted);
        ticket.cut = true;
        let rest = self.lanes[two].lay::<R>(two as u16, rest, behind, chunk, later);
        self.lanes[one].rests[ticket.slot as usize] = Some(Rest { ticket: rest, tail });
        self.out += 2;
        Some(ticket)
    }

    fn back(&self, ticket: &Ticket) -> Option<bool> {
        let back = self.lanes[ticket.lane as usize].back(ticket);
        let Some(rest) = self.rest(ticket) else {
            return back;
        };
        let later = self.lanes[rest.ticket.lane as usize].back(&rest.ticket);
        Some(back? & later?)
    }

    fn rest(&self, ticket: &Ticket) -> Option<&Rest> {
        if !ticket.cut {
            return None;
        }
        self.lanes[ticket.lane as usize].rests[ticket.slot as usize].as_ref()
    }

    fn give_back<R: Rules>(&mut self, ticket: &Ticket) {
        if let Some(rest) = self.rest(ticket) {
            let (lane, slot) = (rest.ticket.lane as usize, rest.ticket.slot);
            self.lanes[lane].give_back::<R>(slot);
            self.out -= 1;
        }
        self.lanes[ticket.lane as usize].give_back::<R>(ticket.slot);
        self.out -= 1;
    }

    fn read(&self, ticket: &Ticket) -> Back<'_> {
        let Lane { ring, notes, .. } = &self.lanes[ticket.lane as usize];
        let (slot, mut parts) = (ticket.slot as usize, ticket.parts as usize);
        let row = &ring.sums[slot * ring.parts..][..ring.parts];
        let rest = self.rest(ticket).map(|rest| {
            let from = &self.lanes[rest.ticket.lane as usize].ring;
            let at = rest.ticket.slot as usize;
            let mut later = &from.sums[at * from.parts..][..rest.ticket.parts as usize];
            if rest.tail > 0 {
                let joint = &row[parts - 1];
                let halves = [joint, &later[0]].map(|sum| sum.load(Ordering::Relaxed));
                let tail = self.crc.zero_run(u64::from(rest.tail));
                let whole = self.crc.combine(halves[0], &tail, halves[1]);
                joint.store(whole, Ordering::Relaxed);
                later = &later[1..];
            }
            for (to, sum) in row[parts..].iter().zip(later) {
                to.store(sum.load(Ordering::Relaxed), Ordering::Relaxed);
            }
            parts += later.len();
            &from.results[at * RESULT_WORDS..][..RESULT_WORDS]
        });
        Back {
            sums: &row[..parts],
            note: notes[slot].as_ref(),
            result: &ring.results[slot * RESULT_WORDS..][..RESULT_WORDS],
            rest,
        }
    }
}

impl Lane {
    fn takes(&self, bytes: &[u8], first: u32, chunk: u32) -> bool {
        let ring = &*self.ring;
        let total = u32::try_from(bytes.len()).unwrap_or(0);
        total > 0
            && chunk > 0
            && parts_of(total, first, chunk) as usize <= ring.parts
            && !self.free.is_empty()
            && !ring.ended.load(Ordering::Acquire)
    }

    fn hand<R: Rules>(
        &mut self,
        lane: u16,
        bytes: &[u8],
        first: u32,
        chunk: u32,
        noted: Option<Noted>,
    ) -> Option<Ticket> {
        self.takes(bytes, first, chunk)
            .then(|| self.lay::<R>(lane, bytes, first, chunk, noted))
    }

    fn lay<R: Rules>(
        &mut self,
        lane: u16,
        bytes: &[u8],
        first: u32,
        chunk: u32,
        noted: Option<Noted>,
    ) -> Ticket {
        let ring = &*self.ring;
        let total = bytes.len() as u32;
        let parts = parts_of(total, first, chunk);
        let Some(&slot) = self.free.last() else {
            unreachable!("a ring that takes a job has a place")
        };
        if R::ONE_JOB {
            self.free.pop();
        }
        let job = &ring.jobs[slot as usize];
        job.base.store(bytes.as_ptr().cast_mut(), Ordering::Relaxed);
        job.total.store(total, Ordering::Relaxed);
        job.first.store(first, Ordering::Relaxed);
        job.chunk.store(chunk, Ordering::Relaxed);
        job.noted
            .store(u32::from(noted.is_some()), Ordering::Relaxed);
        if let Some(noted) = noted {
            job.at.store(noted.at, Ordering::Relaxed);
            job.whole.store(noted.total, Ordering::Relaxed);
            for (word, value) in job.note.iter().zip(noted.note) {
                word.store(value, Ordering::Relaxed);
            }
        }
        self.notes[slot as usize] = noted.map(|noted| noted.note);
        ring.order[self.told as usize & (ring.order.len() - 1)].store(slot, Ordering::Relaxed);
        self.told += 1;
        self.last = (slot, self.told);
        ring.told.0.store(self.told, Ordering::Release);
        self.owed += u64::from(total);
        Ticket {
            lane,
            parts: parts as u16,
            slot,
            seq: self.told,
            cut: false,
        }
    }

    fn owes(&self) -> u64 {
        let (slot, seq) = self.last;
        let ended = || self.ring.jobs[slot as usize].done.load(Ordering::Relaxed) == seq;
        if self.owed == 0 || ended() {
            0
        } else {
            self.owed
        }
    }

    fn back(&self, ticket: &Ticket) -> Option<bool> {
        let ring = &*self.ring;
        let done = &ring.jobs[ticket.slot as usize].done;
        if done.load(Ordering::Acquire) == ticket.seq {
            Some(true)
        } else if ring.ended.load(Ordering::Acquire) {
            Some(done.load(Ordering::Acquire) == ticket.seq)
        } else {
            None
        }
    }

    fn give_back<R: Rules>(&mut self, slot: u32) {
        if R::ONE_JOB {
            self.free.push(slot);
        }
        let job = &self.ring.jobs[slot as usize];
        self.owed -= u64::from(job.total.load(Ordering::Relaxed));
    }
}

pub struct HitTaker {
    ring: Arc<Ring>,
    crc: Crc32c,
    next: u64,
    part: u32,
    result: Box<HitResult>,
}

impl HitTaker {
    pub(super) fn step<R: Rules>(
        &mut self,
        fold: impl FnOnce(RawChunk, &mut HitResult) -> u32,
    ) -> bool {
        let ring = &*self.ring;
        let told = ring.told.0.load(Ordering::Acquire);
        if self.next == told {
            return false;
        }
        let mask = ring.order.len() - 1;
        let place = |job: &Job| {
            (
                job.base.load(Ordering::Relaxed).cast_const(),
                job.total.load(Ordering::Relaxed),
                job.first.load(Ordering::Relaxed),
                job.chunk.load(Ordering::Relaxed),
            )
        };
        let slot = ring.order[self.next as usize & mask].load(Ordering::Relaxed) as usize;
        let job = &ring.jobs[slot];
        let (base, total, first, chunk) = place(job);
        let parts = parts_of(total, first, chunk);
        let ahead = if self.part + 1 < parts {
            let (start, len) = span_of(self.part + 1, total, first, chunk);
            Some((base.wrapping_add(start), len))
        } else if self.next + 1 < told {
            let next = ring.order[(self.next + 1) as usize & mask].load(Ordering::Relaxed);
            let (base, total, first, chunk) = place(&ring.jobs[next as usize]);
            Some((base, span_of(0, total, first, chunk).1))
        } else {
            None
        };
        if let Some((from, len)) = ahead {
            for line in (0..len).step_by(LINE) {
                hint_read(from.wrapping_add(line));
            }
        }
        let (start, len) = span_of(self.part, total, first, chunk);
        let noted = (job.noted.load(Ordering::Relaxed) != 0).then(|| Noted {
            note: std::array::from_fn(|at| job.note[at].load(Ordering::Relaxed)),
            at: job.at.load(Ordering::Relaxed) + start as u64,
            total: job.whole.load(Ordering::Relaxed),
        });
        if noted.is_some() && self.part == 0 {
            self.result.fill(0);
        }
        let raw = RawChunk {
            base: base.wrapping_add(start),
            len,
            noted,
            part: self.part,
            parts,
        };
        let sum = fold(raw, &mut self.result);
        self.part += 1;
        let ends = self.part == parts;
        let slot_sum = &ring.sums[slot * ring.parts + self.part as usize - 1];
        let store_sum = || slot_sum.store(sum, Ordering::Relaxed);
        let store_result = || {
            if noted.is_some() && ends {
                let row = &ring.results[slot * RESULT_WORDS..][..RESULT_WORDS];
                let words = words_under(self.result[0]).unwrap_or(1);
                #[cfg(test)]
                count_ring_words(0, words);
                for (word, value) in row[..words].iter().zip(self.result.iter()) {
                    word.store(*value, Ordering::Relaxed);
                }
            }
        };
        if R::SUM_FIRST {
            store_sum();
        }
        if R::RESULT_FIRST {
            store_result();
        }
        if ends {
            #[cfg(test)]
            count_ring_words(2, 1);
            job.done.store(self.next + 1, Ordering::Release);
        }
        if !R::SUM_FIRST {
            store_sum();
        }
        if !R::RESULT_FIRST {
            store_result();
        }
        if ends {
            self.part = 0;
            self.next += 1;
        }
        true
    }
}

impl Drop for HitTaker {
    fn drop(&mut self) {
        self.ring.ended.store(true, Ordering::Release);
    }
}

pub(super) struct Lent<B, R: Rules = Kept> {
    held: ManuallyDrop<B>,
    ticket: Cell<Option<Ticket>>,
    rules: PhantomData<R>,
}

impl<B: Arrived, R: Rules> Lent<B, R> {
    pub(super) fn new(held: B) -> Self {
        Self {
            held: ManuallyDrop::new(held),
            ticket: Cell::new(None),
            rules: PhantomData,
        }
    }

    pub(super) fn held(&self) -> &B {
        &self.held
    }

    pub(super) fn is_out(&self) -> bool {
        let ticket = self.ticket.take();
        let out = ticket.is_some();
        self.ticket.set(ticket);
        out
    }

    pub(super) fn is_back(&self, hits: &HitChecks) -> bool {
        let ticket = self.ticket.take();
        let back = ticket.as_ref().and_then(|job| hits.back(job));
        self.ticket.set(ticket);
        back == Some(true)
    }

    pub(super) fn hand(
        &self,
        hits: &mut HitChecks,
        range: Range<usize>,
        first: u32,
        chunk: u32,
        noted: Option<Noted>,
    ) -> bool {
        self.lend(range, |bytes| hits.hand::<R>(bytes, first, chunk, noted))
    }

    pub(super) fn hand_two(
        &self,
        hits: &mut HitChecks,
        range: Range<usize>,
        first: u32,
        chunk: u32,
        noted: Option<Noted>,
        cut: usize,
    ) -> bool {
        self.lend(range, |bytes| {
            hits.hand_two::<R>(bytes, first, chunk, noted, cut)
        })
    }

    fn lend(&self, range: Range<usize>, lay: impl FnOnce(&[u8]) -> Option<Ticket>) -> bool {
        if self.is_out() {
            return false;
        }
        let ticket = self.held.arrived().get(range).and_then(lay);
        let handed = ticket.is_some();
        self.ticket.set(ticket);
        handed
    }

    pub(super) fn settle<'h>(&self, hits: &'h mut HitChecks) -> Settled<'h> {
        let Some(ticket) = self.ticket.take() else {
            return Settled::Free;
        };
        let Some(back) = hits.back(&ticket) else {
            self.ticket.set(Some(ticket));
            return Settled::Out;
        };
        hits.give_back::<R>(&ticket);
        if back {
            Settled::Back(hits.read(&ticket))
        } else {
            Settled::Ended
        }
    }

    pub(super) fn into_held(self) -> B {
        assert!(
            !self.is_out(),
            "a hold gives its bytes up with its job back"
        );
        let mut hold = ManuallyDrop::new(self);
        // SAFETY: `ManuallyDrop` suppresses `Lent::drop`, so this call takes sole ownership of `held`.
        unsafe { ManuallyDrop::take(&mut hold.held) }
    }
}

impl<B, R: Rules> Drop for Lent<B, R> {
    fn drop(&mut self) {
        if !R::HELD || self.ticket.get_mut().is_none() {
            // SAFETY: `into_held` suppresses this drop for the hold it empties, so `held` is dropped once.
            unsafe { ManuallyDrop::drop(&mut self.held) }
        }
    }
}

/// # Safety
///
/// The bytes `arrived` returns stay at one address, unchanged, for the value's whole life, wherever the value moves.
pub(super) unsafe trait Arrived {
    fn arrived(&self) -> &[u8];
}

// SAFETY: a read's bytes lie in its pool buffer, which the device has finished writing and which stays the read's until the value drops.
unsafe impl Arrived for super::super::device::ReadDone<'_> {
    fn arrived(&self) -> &[u8] {
        self.bytes()
    }
}

struct Sum(Crc32c);

impl HitFold for Sum {
    fn fold(&mut self, chunk: HitChunk<'_>, _: &mut HitResult) -> u32 {
        self.0.checksum(chunk.bytes)
    }
}

impl HitTaker {
    pub fn take_one(&mut self) -> bool {
        self.take_one_with(&mut Sum(self.crc))
    }

    pub fn take_one_with(&mut self, fold: &mut impl HitFold) -> bool {
        self.step::<Kept>(|raw, result| {
            // SAFETY: the owner took `base..base + len` from the arrived bytes of a `Lent`, which keeps them in place and unchanged until it sees this job's end or this taker's drop.
            let bytes = unsafe { std::slice::from_raw_parts(raw.base, raw.len) };
            let chunk = HitChunk {
                note: raw.noted.as_ref().map(|noted| &noted.note),
                at: raw.noted.map_or(0, |noted| noted.at),
                total: raw.noted.map_or(0, |noted| noted.total),
                part: raw.part,
                parts: raw.parts,
                bytes,
            };
            fold.fold(chunk, result)
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChecksApartRefusal {
    Given,
    Shape,
    Budget(super::super::ledger::EngineBudgetExceeded),
}

impl<P: super::super::os::Platform, D: super::super::device::Disk> super::Volume<'_, '_, P, D> {
    pub fn check_hits_apart(
        &mut self,
        threads: usize,
        budget: &mut super::super::ledger::EngineBudget,
    ) -> Result<Vec<HitTaker>, ChecksApartRefusal> {
        if self.hits.is_some() {
            return Err(ChecksApartRefusal::Given);
        }
        let shape = self.read_shape();
        let (buffers, reads, parts) = (shape.response_buffers, shape.read_ops, shape.read_windows);
        let bytes = (shape.hit_checks(threads)).ok_or(ChecksApartRefusal::Shape)?;
        budget.charge(bytes).map_err(ChecksApartRefusal::Budget)?;
        let (checks, takers) = HitChecks::start(threads, buffers, reads, parts, self.crc)
            .ok_or(ChecksApartRefusal::Shape)?;
        self.hits = Some(checks);
        Ok(takers)
    }

    pub fn hit_bytes_owed(&self) -> impl Iterator<Item = u64> + '_ {
        self.hits.iter().flat_map(HitChecks::owed)
    }

    pub fn uploads_owe(&mut self, owed: impl Iterator<Item = u64>) {
        if let Some(hits) = &mut self.hits {
            hits.uploads_owe(owed);
        }
    }

    pub fn hit_jobs_out(&self) -> u32 {
        self.hits.as_ref().map_or(0, HitChecks::out)
    }

    /// The jobs of hits whose verdict the volume took back from the checking thread.
    #[cfg(any(test, feature = "measure"))]
    pub(crate) fn hit_verdicts(&self) -> u64 {
        self.hits.as_ref().map_or(0, HitChecks::given_back)
    }
}

impl super::attach::ReadShape {
    /// The bytes [`Volume::check_hits_apart`](super::Volume::check_hits_apart) charges for a volume of this shape, or `None` for a shape it refuses.
    pub(crate) fn hit_checks(&self, threads: usize) -> Option<usize> {
        let (buffers, reads) = (self.response_buffers, self.read_ops);
        HitChecks::charge(threads, buffers, reads, self.read_windows)
    }
}
