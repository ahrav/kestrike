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

const DONE_BITS: u32 = 16;

pub const NOTE_WORDS: usize = 6;
pub const RESULT_WORDS: usize = 82;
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
}

pub(super) struct Back<'h> {
    pub(super) sums: &'h [AtomicU32],
    pub(super) note: Option<&'h HitNote>,
    result: &'h [AtomicU64],
}

impl Back<'_> {
    pub(super) fn result(&self) -> HitResult {
        std::array::from_fn(|at| self.result[at].load(Ordering::Relaxed))
    }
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
    owed: u64,
    uploads: u64,
    free: Vec<u32>,
    notes: Box<[Option<HitNote>]>,
}

pub(super) struct HitChecks {
    lanes: Box<[Lane]>,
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
            owed: 0,
            uploads: 0,
            free: (0..places).rev().collect(),
            notes: vec![None; places as usize].into_boxed_slice(),
        };
        (lane, taker)
    }
}

impl HitChecks {
    pub(super) fn charge(threads: usize, places: u32, reads: u32, parts: u32) -> Option<usize> {
        if places == 0 || parts == 0 || u64::from(parts) >> DONE_BITS != 0 {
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
            out: 0,
            kept: vec![(0, None); reads as usize].into_boxed_slice(),
        };
        Some((checks, takers))
    }

    pub(super) fn out(&self) -> u32 {
        self.out
    }

    pub(super) fn owed(&self) -> impl Iterator<Item = u64> + '_ {
        self.lanes.iter().map(|lane| lane.owed)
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
        let least = (0..count).min_by_key(|&at| self.lanes[at].owed + self.lanes[at].uploads)?;
        let ticket = (least..least + count).find_map(|at| {
            let at = at % count;
            self.lanes[at].hand::<R>(at as u16, bytes, first, chunk, noted)
        })?;
        self.out += 1;
        Some(ticket)
    }

    fn give_back<R: Rules>(&mut self, ticket: Ticket) {
        self.lanes[ticket.lane as usize].give_back::<R>(ticket);
        self.out -= 1;
    }
}

impl Lane {
    fn hand<R: Rules>(
        &mut self,
        lane: u16,
        bytes: &[u8],
        first: u32,
        chunk: u32,
        noted: Option<Noted>,
    ) -> Option<Ticket> {
        let ring = &*self.ring;
        let total = u32::try_from(bytes.len()).ok().filter(|&total| total > 0)?;
        let parts = parts_of(total, first, chunk.max(1));
        if chunk == 0 || parts as usize > ring.parts || ring.ended.load(Ordering::Acquire) {
            return None;
        }
        let slot = *self.free.last()?;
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
        ring.told.0.store(self.told, Ordering::Release);
        self.owed += u64::from(total);
        Some(Ticket {
            lane,
            parts: parts as u16,
            slot,
            seq: self.told,
        })
    }

    fn back(&self, ticket: &Ticket) -> Option<bool> {
        let ring = &*self.ring;
        let back = ticket.seq << DONE_BITS | u64::from(ticket.parts);
        let done = &ring.jobs[ticket.slot as usize].done;
        if done.load(Ordering::Acquire) == back {
            Some(true)
        } else if ring.ended.load(Ordering::Acquire) {
            Some(done.load(Ordering::Acquire) == back)
        } else {
            None
        }
    }

    fn give_back<R: Rules>(&mut self, ticket: Ticket) {
        if R::ONE_JOB {
            self.free.push(ticket.slot);
        }
        let job = &self.ring.jobs[ticket.slot as usize];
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
        let done = (self.next + 1) << DONE_BITS | u64::from(self.part);
        let slot_sum = &ring.sums[slot * ring.parts + self.part as usize - 1];
        let store_sum = || slot_sum.store(sum, Ordering::Relaxed);
        let store_result = || {
            if noted.is_some() && self.part == parts {
                let row = &ring.results[slot * RESULT_WORDS..][..RESULT_WORDS];
                for (word, value) in row.iter().zip(self.result.iter()) {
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
        job.done.store(done, Ordering::Release);
        if !R::SUM_FIRST {
            store_sum();
        }
        if !R::RESULT_FIRST {
            store_result();
        }
        if self.part == parts {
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
        let job = ticket.as_ref();
        let back = job.and_then(|job| hits.lanes[usize::from(job.lane)].back(job));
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
        if self.is_out() {
            return false;
        }
        let ticket = (self.held.arrived().get(range))
            .and_then(|bytes| hits.hand::<R>(bytes, first, chunk, noted));
        let handed = ticket.is_some();
        self.ticket.set(ticket);
        handed
    }

    pub(super) fn settle<'h>(&self, hits: &'h mut HitChecks) -> Settled<'h> {
        let Some(ticket) = self.ticket.take() else {
            return Settled::Free;
        };
        let lane = ticket.lane as usize;
        let Some(back) = hits.lanes[lane].back(&ticket) else {
            self.ticket.set(Some(ticket));
            return Settled::Out;
        };
        let (slot, parts) = (ticket.slot as usize, ticket.parts as usize);
        hits.give_back::<R>(ticket);
        if back {
            let Lane { ring, notes, .. } = &hits.lanes[lane];
            Settled::Back(Back {
                sums: &ring.sums[slot * ring.parts..][..parts],
                note: notes[slot].as_ref(),
                result: &ring.results[slot * RESULT_WORDS..][..RESULT_WORDS],
            })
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
            // SAFETY: the owner took `base..base + len` from the arrived bytes of a `Lent`, which keeps them in place and unchanged until it sees this job's last count or this taker's drop.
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
